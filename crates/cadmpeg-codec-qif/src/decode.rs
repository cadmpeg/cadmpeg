// SPDX-License-Identifier: Apache-2.0
//! ISO 23952 QIF document decode and CADIR v11 lowering.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::point_cloud::PointCloud;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{Meshed, ShadedVertex, Tessellation, TessellationMesh};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::container::{self, insert_attribute, MAX_QIF_XML_BYTES};
use crate::dialect;
use crate::ids;
use crate::loss::QifLossCode;
use crate::model::{
    QifCharacteristicRecord, QifDatumRecord, QifDocumentRecord, QifFeatureRecord, QifPlanRecord,
    QifProductMetaRecord, QifResourceRecord, QifResultsRecord, QifRuleRecord, QifStatisticsRecord,
    ARENA_CHARACTERISTICS, ARENA_DATUMS, ARENA_DOCUMENTS, ARENA_FEATURES, ARENA_PLANS,
    ARENA_PRODUCT_META, ARENA_RESOURCES, ARENA_RESULTS, ARENA_RULES, ARENA_STATISTICS,
};
use crate::validate::{validate_offline, OfflineSchemaCatalog};
use crate::xml::{
    self, ComponentTarget, QifDocument, QifPointCloud, QifProduct, QifSurfaceMesh, RawTransform,
    RootProductRef,
};
use cadmpeg_ir::native::NativeToken;

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let view = container::open(root)?;
    let bytes = view.window();
    let mut losses = Vec::new();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();

    if ctx.container_only() {
        let probe = xml::probe_root_header(bytes);
        let (version, layers) = dialect::classify(
            probe.version_qif.as_deref(),
            probe.namespace.as_deref(),
            probe.id_max.as_deref(),
            &[],
        );
        if version.is_none() {
            losses.push(QifLossCode::DialectUnverified.note(format!(
                "QIF document declares an unrecognized or absent version ({}); decoded with qif:3.0 grammar",
                probe.version_qif.as_deref().unwrap_or("unspecified")
            )));
        }
        if let Some(ver) = probe.version_qif {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("qif.version"),
                ver,
            );
        }
        let mut ir = CadIr::empty();
        ir.source = Some(SourceMeta::classified(layers, attributes));
        ir.finalize();
        let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
        body.losses = losses;
        return Ok(Decoded {
            ir,
            source_fidelity: SourceFidelity::for_root(root),
            body,
        });
    }

    let doc = if u64_from_index(bytes.len()) > MAX_QIF_XML_BYTES {
        losses.push(
            QifLossCode::DocumentUnreadable.note("QIF XML document exceeds admission size bound"),
        );
        None
    } else {
        match xml::parse_qif_document(ctx, bytes) {
            Ok(doc) => Some(doc),
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
            Err(error) => {
                losses.push(
                    QifLossCode::DocumentUnreadable
                        .note(format!("QIF XML document could not be parsed: {error}")),
                );
                None
            }
        }
    };

    let Some(doc) = doc else {
        let probe = xml::probe_root_header(bytes);
        let (version, layers) = dialect::classify(
            probe.version_qif.as_deref(),
            probe.namespace.as_deref(),
            probe.id_max.as_deref(),
            &[],
        );
        if version.is_none() {
            losses.push(
                QifLossCode::DialectUnverified
                    .note("QIF document declares an unrecognized or absent version"),
            );
        }
        let mut ir = CadIr::empty();
        ir.source = Some(SourceMeta::classified(layers, attributes));
        ir.finalize();
        let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
        body.losses = losses;
        return Ok(Decoded {
            ir,
            source_fidelity: SourceFidelity::for_root(root),
            body,
        });
    };

    let (version, layers) = dialect::classify(
        doc.version_qif.as_deref(),
        doc.namespace.as_deref(),
        doc.id_max.as_deref(),
        &doc.sections,
    );
    if version.is_none() {
        losses.push(QifLossCode::DialectUnverified.note(format!(
            "QIF document declares an unrecognized or absent version ({}); decoded with qif:3.0 grammar",
            doc.version_qif.as_deref().unwrap_or("unspecified")
        )));
    }
    if doc.inventory_capped {
        losses.push(
            QifLossCode::InventoryCapped
                .note("QIF document inventory reached decoder cardinality bounds"),
        );
    }

    let (mm_per_unit, unit_system) = resolve_units(&doc, &mut losses);
    record_document_attributes(&doc, mm_per_unit, &mut attributes);

    let mut ir = CadIr::empty();
    let (brep_result, pmi_result) = lower_model(
        &doc,
        mm_per_unit,
        unit_system.as_ref(),
        &mut ir,
        &mut losses,
    );
    store_native_exchange(ctx, token, &doc, &mut ir, &mut losses)?;
    emit_pending_losses(&doc, &brep_result, &pmi_result, &mut losses);

    ir.source = Some(SourceMeta::classified(layers, attributes));
    ir.finalize();

    let geometry_transferred = ir.has_transferred_geometry() || !ir.geometry.bodies.is_empty();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry_transferred));
    body.losses = losses;

    Ok(Decoded {
        ir,
        source_fidelity: SourceFidelity::for_root(root),
        body,
    })
}

fn store_native_exchange(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    doc: &QifDocument,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let exchange = &doc.exchange;
    let ns = ir.native.own_mut(token);

    let set_err = |arena: &str, err: cadmpeg_ir::native::NativeConvertError| {
        CodecError::malformed(format!(
            "failed to record QIF native arena `{arena}`: {err}"
        ))
    };

    ns.set_arena(
        ctx,
        ARENA_DOCUMENTS,
        &[QifDocumentRecord::from_context(exchange.context.clone())],
    )
    .map_err(|e| set_err(ARENA_DOCUMENTS, e))?;

    if !exchange.product_meta.nodes.is_empty()
        || !exchange.product_meta.components.is_empty()
        || !exchange.product_meta.assembly_paths.is_empty()
    {
        ns.set_arena(
            ctx,
            ARENA_PRODUCT_META,
            &[QifProductMetaRecord::new(exchange.product_meta.clone())],
        )
        .map_err(|e| set_err(ARENA_PRODUCT_META, e))?;
    }

    if !exchange.datums.definitions.is_empty()
        || !exchange.datums.targets.is_empty()
        || !exchange.datums.reference_frames.is_empty()
    {
        ns.set_arena(
            ctx,
            ARENA_DATUMS,
            &[QifDatumRecord::new(exchange.datums.clone())],
        )
        .map_err(|e| set_err(ARENA_DATUMS, e))?;
    }

    if !exchange.features.definitions.is_empty()
        || !exchange.features.nominals.is_empty()
        || !exchange.features.items.is_empty()
    {
        ns.set_arena(
            ctx,
            ARENA_FEATURES,
            &[QifFeatureRecord::new(exchange.features.clone())],
        )
        .map_err(|e| set_err(ARENA_FEATURES, e))?;
    }

    if !exchange.characteristics.definitions.is_empty()
        || !exchange.characteristics.nominals.is_empty()
        || !exchange.characteristics.items.is_empty()
    {
        ns.set_arena(
            ctx,
            ARENA_CHARACTERISTICS,
            &[QifCharacteristicRecord::new(
                exchange.characteristics.clone(),
            )],
        )
        .map_err(|e| set_err(ARENA_CHARACTERISTICS, e))?;
    }

    if !exchange.resources.devices.is_empty()
        || !exchange.resources.fixtures.is_empty()
        || !exchange.resources.sensors.is_empty()
        || !exchange.resources.rooms.is_empty()
    {
        ns.set_arena(
            ctx,
            ARENA_RESOURCES,
            &[QifResourceRecord::new(exchange.resources.clone())],
        )
        .map_err(|e| set_err(ARENA_RESOURCES, e))?;
    }

    if !exchange.rules.plan_creation_rules.is_empty() || !exchange.rules.refinement_rules.is_empty()
    {
        ns.set_arena(
            ctx,
            ARENA_RULES,
            &[QifRuleRecord::new(exchange.rules.clone())],
        )
        .map_err(|e| set_err(ARENA_RULES, e))?;
    }

    if !exchange.plans.is_empty() {
        let records: Vec<QifPlanRecord> = exchange
            .plans
            .iter()
            .cloned()
            .map(QifPlanRecord::new)
            .collect();
        ns.set_arena(ctx, ARENA_PLANS, &records)
            .map_err(|e| set_err(ARENA_PLANS, e))?;
    }

    if !exchange.results.is_empty() {
        let records: Vec<QifResultsRecord> = exchange
            .results
            .iter()
            .cloned()
            .map(QifResultsRecord::new)
            .collect();
        ns.set_arena(ctx, ARENA_RESULTS, &records)
            .map_err(|e| set_err(ARENA_RESULTS, e))?;
    }

    if !exchange.statistics.is_empty() {
        let records: Vec<QifStatisticsRecord> = exchange
            .statistics
            .iter()
            .cloned()
            .map(QifStatisticsRecord::new)
            .collect();
        ns.set_arena(ctx, ARENA_STATISTICS, &records)
            .map_err(|e| set_err(ARENA_STATISTICS, e))?;
    }

    let report = validate_offline(exchange, &OfflineSchemaCatalog::default_qif3());
    for diag in &report.diagnostics {
        losses.push(diag.to_loss_note());
    }
    Ok(())
}

fn resolve_units(doc: &QifDocument, losses: &mut Vec<LossNote>) -> (f64, Option<UnitSystem>) {
    let has_spatial = !doc.product.surface_meshes.is_empty()
        || !doc.product.point_clouds.is_empty()
        || !doc.product.transforms.is_empty()
        || !doc.exact_brep.is_empty()
        || doc
            .product
            .components
            .iter()
            .any(|c| c.inline_transform.is_some());

    let mm_per_unit = if let Some(mm) = doc.units.linear_mm_per_unit {
        mm
    } else if doc.units.linear_declared {
        losses.push(QifLossCode::UnitsUnrecognized.note(format!(
            "QIF PrimaryUnits LinearUnit `{}` could not be converted to millimeters; assuming 1.0 mm/unit",
            doc.units
                .linear_unit_name
                .as_deref()
                .unwrap_or("unspecified")
        )));
        1.0
    } else {
        if has_spatial {
            losses.push(QifLossCode::UnitsAssumed.note(
                "QIF document omits FileUnits/PrimaryUnits/LinearUnit; assuming millimeters",
            ));
        }
        1.0
    };

    let unit_system = doc.units.linear_symbol.map(|length| UnitSystem {
        angle: doc.units.angular_symbol,
        mass: doc.units.mass_symbol,
        time: doc.units.time_symbol,
        ..UnitSystem::new(length)
    });

    (mm_per_unit, unit_system)
}

fn lower_model(
    doc: &QifDocument,
    mm_per_unit: f64,
    unit_system: Option<&UnitSystem>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> (
    crate::brep_lower::BrepLowerResult,
    crate::pmi_lower::PmiLowerResult,
) {
    let product = &doc.product;
    let has_products = !product.parts.is_empty() || !product.assemblies.is_empty();
    let has_meshes = !product.surface_meshes.is_empty() || !product.face_meshes.is_empty();
    let has_clouds = !product.point_clouds.is_empty();
    let has_exact_brep = !doc.exact_brep.is_empty();
    let has_views = !product.saved_views.is_empty();
    if !has_products && !has_meshes && !has_clouds && !has_exact_brep && !has_views {
        let pmi_result = crate::pmi_lower::lower_pmi(
            &doc.exchange,
            &doc.pmi_extras,
            &crate::brep_lower::QifTopologyMap::default(),
            mm_per_unit,
            doc.units.angular_rad_per_unit,
            ir,
        );
        return (crate::brep_lower::BrepLowerResult::default(), pmi_result);
    }

    // Build lookup maps for QIF Parts and Assemblies.
    let part_ids: BTreeSet<u64> = product.parts.iter().map(|p| p.id).collect();
    let assembly_ids: BTreeSet<u64> = product.assemblies.iter().map(|a| a.id).collect();
    let external_parts: BTreeSet<u64> = product
        .parts
        .iter()
        .filter(|p| p.external_ref.is_some())
        .map(|p| p.id)
        .collect();
    let external_assemblies: BTreeSet<u64> = product
        .assemblies
        .iter()
        .filter(|a| a.external_ref.is_some())
        .map(|a| a.id)
        .collect();

    // Determine which targets are referenced by components so we never mark a
    // placed prototype as the root definition (CADIR forbids occurrences placing
    // the root definition).
    let mut placed_parts: BTreeSet<u64> = BTreeSet::new();
    let mut placed_assemblies: BTreeSet<u64> = BTreeSet::new();
    let component_by_id: BTreeMap<u64, &xml::QifComponent> =
        product.components.iter().map(|c| (c.id, c)).collect();
    for asm in &product.assemblies {
        if asm.external_ref.is_some() {
            continue;
        }
        for &comp_id in &asm.component_ids {
            if let Some(comp) = component_by_id.get(&comp_id) {
                match comp.target {
                    Some(ComponentTarget::Part(pid)) => {
                        placed_parts.insert(pid);
                    }
                    Some(ComponentTarget::Assembly(aid)) => {
                        placed_assemblies.insert(aid);
                    }
                    None => {}
                }
            }
        }
    }

    // Choose whether an existing internal part/assembly is the single root,
    // or whether we synthesize a document root (`qif:model:document#0`).
    let direct_root = select_direct_root(
        product,
        &part_ids,
        &assembly_ids,
        &external_parts,
        &external_assemblies,
        &placed_parts,
        &placed_assemblies,
    );

    let root_def_id = match direct_root {
        Some(DirectRoot::Part(pid)) => ids::part(pid),
        Some(DirectRoot::Assembly(aid)) => ids::assembly(aid),
        None => ids::document(),
    };

    let mut defs_by_id: BTreeMap<ProductDefinitionId, ProductDefinition> = BTreeMap::new();
    let mut internal_def_ids: BTreeSet<ProductDefinitionId> = BTreeSet::new();

    if direct_root.is_none() {
        let mut root_def = ProductDefinition::root(ids::document(), ExternalDocument::default());
        root_def.kind = Some(
            if !product.assemblies.is_empty() || product.parts.len() > 1 {
                ProductDefinitionKind::Assembly
            } else {
                ProductDefinitionKind::Part
            },
        );
        root_def.source_name.clone_from(&doc.header.name);
        root_def.description.clone_from(&doc.header.description);
        root_def.part_number.clone_from(&doc.header.model_number);
        root_def.units = unit_system.cloned();
        if let Some(qpid) = &doc.qpid {
            root_def
                .bom_properties
                .insert(cadmpeg_core::nonblank_const!("qif.qpid"), qpid.clone());
        }
        internal_def_ids.insert(root_def.id.clone());
        defs_by_id.insert(root_def.id.clone(), root_def);
    }

    // Create ProductDefinitions for Parts.
    for part in &product.parts {
        let def_id = ids::part(part.id);
        let is_root = direct_root == Some(DirectRoot::Part(part.id));
        let storage = if is_root {
            Storage::File {
                document: ExternalDocument::default(),
                source: None,
            }
        } else if let Some(ext) = &part.external_ref {
            losses.push(QifLossCode::ExternalReferenceUnresolved.note(format!(
                "QIF Part id={} references external definition `{ext}` which is not resolved",
                part.id
            )));
            Storage::External(ExternalDocument::default())
        } else {
            Storage::Embedded
        };
        if !matches!(storage, Storage::External(_)) {
            internal_def_ids.insert(def_id.clone());
        }
        let mut def = ProductDefinition::new(def_id.clone(), storage);
        def.kind = Some(ProductDefinitionKind::Part);
        def.source_name.clone_from(&part.name);
        def.part_number.clone_from(&part.model_number);
        def.description.clone_from(&part.description);
        def.units = unit_system.cloned();
        def.bom_properties
            .insert(cadmpeg_core::nonblank_const!("qif.id"), part.id.to_string());
        if let Some(qpid) = &part.qpid {
            def.bom_properties
                .insert(cadmpeg_core::nonblank_const!("qif.qpid"), qpid.clone());
        }
        defs_by_id.insert(def_id, def);
    }

    // Create ProductDefinitions for Assemblies.
    for asm in &product.assemblies {
        let def_id = ids::assembly(asm.id);
        let is_root = direct_root == Some(DirectRoot::Assembly(asm.id));
        let storage = if is_root {
            Storage::File {
                document: ExternalDocument::default(),
                source: None,
            }
        } else if let Some(ext) = &asm.external_ref {
            losses.push(QifLossCode::ExternalReferenceUnresolved.note(format!(
                "QIF Assembly id={} references external definition `{ext}` which is not resolved",
                asm.id
            )));
            Storage::External(ExternalDocument::default())
        } else {
            Storage::Embedded
        };
        if !matches!(storage, Storage::External(_)) {
            internal_def_ids.insert(def_id.clone());
        }
        let mut def = ProductDefinition::new(def_id.clone(), storage);
        def.kind = Some(ProductDefinitionKind::Assembly);
        def.source_name.clone_from(&asm.name);
        def.part_number.clone_from(&asm.model_number);
        def.description.clone_from(&asm.description);
        def.units = unit_system.cloned();
        def.bom_properties
            .insert(cadmpeg_core::nonblank_const!("qif.id"), asm.id.to_string());
        if let Some(qpid) = &asm.qpid {
            def.bom_properties
                .insert(cadmpeg_core::nonblank_const!("qif.qpid"), qpid.clone());
        }
        defs_by_id.insert(def_id, def);
    }

    // Lower occurrences from Assembly -> ComponentIds with cycle detection and
    // single-owner enforcement.
    let mut owned_components: BTreeSet<u64> = BTreeSet::new();
    let mut graph_edges: BTreeMap<ProductDefinitionId, Vec<ProductDefinitionId>> = BTreeMap::new();
    let mut occurrences: Vec<Occurrence> = Vec::new();

    for asm in &product.assemblies {
        if asm.external_ref.is_some() {
            continue;
        }
        let owner_id = ids::assembly(asm.id);
        for &comp_id in &asm.component_ids {
            let Some(comp) = component_by_id.get(&comp_id) else {
                losses.push(QifLossCode::ProductReferenceUnresolved.note(format!(
                    "QIF Assembly id={} references missing Component id={comp_id}",
                    asm.id
                )));
                continue;
            };
            if !owned_components.insert(comp_id) {
                losses.push(QifLossCode::ProductReferenceUnresolved.note(format!(
                    "QIF Component id={comp_id} is referenced by more than one Assembly; keeping first owner"
                )));
                continue;
            }
            let Some(proto_id) =
                resolve_component_prototype(comp, &part_ids, &assembly_ids, losses)
            else {
                continue;
            };
            if proto_id == root_def_id || creates_cycle(&graph_edges, &owner_id, &proto_id) {
                losses.push(QifLossCode::ProductCycleBroken.note(format!(
                    "QIF Component id={comp_id} creates an assembly placement cycle and was omitted"
                )));
                continue;
            }
            let transform = resolve_component_transform(comp, product, mm_per_unit, losses);
            let occ_id = ids::component_occurrence(comp.id);
            let mut occ = Occurrence::new(occ_id.clone(), proto_id.clone(), transform);
            occ.name.clone_from(&comp.name);
            occ.visible = comp.hidden.map(|hidden| !hidden);
            if let Some(owner_def) = defs_by_id.get_mut(&owner_id) {
                owner_def.occurrences.push(occ_id);
                graph_edges
                    .entry(owner_id.clone())
                    .or_default()
                    .push(proto_id);
                occurrences.push(occ);
            }
        }
    }

    // If we synthesized a document root, attach RootComponent or top-level
    // unplaced parts/assemblies to it.
    if direct_root.is_none() {
        let mut attach = RootAttachState {
            product,
            component_by_id: &component_by_id,
            part_ids: &part_ids,
            assembly_ids: &assembly_ids,
            placed_parts: &placed_parts,
            placed_assemblies: &placed_assemblies,
            owned_components: &mut owned_components,
            defs_by_id: &mut defs_by_id,
            occurrences: &mut occurrences,
            mm_per_unit,
            losses,
        };
        attach_to_synthesized_root(&mut attach);
    }

    // Map QIF SurfaceMesh / Body / PointCloud ownership to internal ProductDefinitions.
    let surface_owner = build_surface_owner_map(product, &internal_def_ids);
    let point_cloud_owner = build_point_cloud_owner_map(product, &internal_def_ids);

    // Lower SurfaceMesh and FaceMesh tessellations.
    let (emitted_surface_meshes, emitted_face_meshes) = lower_meshes(
        product,
        mm_per_unit,
        &root_def_id,
        &surface_owner,
        ir,
        losses,
    );

    // Lower PointCloud records.
    lower_point_clouds(
        product,
        mm_per_unit,
        &root_def_id,
        &point_cloud_owner,
        ir,
        losses,
    );

    // Lower exact B-rep geometry & topology.
    let part_body_ids: Vec<(u64, Vec<u64>)> = product
        .parts
        .iter()
        .map(|p| (p.id, p.body_ids.clone()))
        .collect();
    let assembly_body_ids: Vec<(u64, Vec<u64>)> = product
        .assemblies
        .iter()
        .map(|a| (a.id, a.body_ids.clone()))
        .collect();
    let body_owners = crate::brep_lower::BodyOwners {
        part_body_ids: &part_body_ids,
        assembly_body_ids: &assembly_body_ids,
        root_def_id: &root_def_id,
    };
    let brep_result = crate::brep_lower::lower_exact_brep(
        &doc.exact_brep,
        mm_per_unit,
        doc.units.angular_rad_per_unit,
        &body_owners,
        &mut defs_by_id,
        ir,
    );

    // Lower semantic PMI/GD&T bound to lowered B-rep topology IDs.
    let pmi_result = crate::pmi_lower::lower_pmi(
        &doc.exchange,
        &doc.pmi_extras,
        &brep_result.map,
        mm_per_unit,
        doc.units.angular_rad_per_unit,
        ir,
    );

    // Lower deduplicated color/transparency appearances.
    let emitted_occurrences: BTreeSet<cadmpeg_ir::ids::OccurrenceId> =
        occurrences.iter().map(|o| o.id.clone()).collect();
    crate::appearances::lower_appearances(
        &product.appearances,
        &crate::appearances::AppearanceLowerCtx {
            topo_map: &brep_result.map,
            emitted_surface_meshes: &emitted_surface_meshes,
            emitted_face_meshes: &emitted_face_meshes,
            defs_by_id: &defs_by_id,
            emitted_occurrences: &emitted_occurrences,
        },
        ir,
    );

    // Lower `<ViewSet>` saved views.
    crate::views::lower_saved_views(
        &product.saved_views,
        mm_per_unit,
        doc.units.angular_rad_per_unit,
        ir,
    );

    ir.model
        .product_definitions
        .extend(defs_by_id.into_values());
    ir.model.occurrences.extend(occurrences);

    (brep_result, pmi_result)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectRoot {
    Part(u64),
    Assembly(u64),
}

fn select_direct_root(
    product: &QifProduct,
    part_ids: &BTreeSet<u64>,
    assembly_ids: &BTreeSet<u64>,
    external_parts: &BTreeSet<u64>,
    external_assemblies: &BTreeSet<u64>,
    placed_parts: &BTreeSet<u64>,
    placed_assemblies: &BTreeSet<u64>,
) -> Option<DirectRoot> {
    if let Some(root_ref) = product.root_ref {
        return match root_ref {
            RootProductRef::Part(id)
                if part_ids.contains(&id)
                    && !external_parts.contains(&id)
                    && !placed_parts.contains(&id) =>
            {
                Some(DirectRoot::Part(id))
            }
            RootProductRef::Assembly(id)
                if assembly_ids.contains(&id)
                    && !external_assemblies.contains(&id)
                    && !placed_assemblies.contains(&id) =>
            {
                Some(DirectRoot::Assembly(id))
            }
            _ => None,
        };
    }

    let unplaced_assemblies: Vec<u64> = product
        .assemblies
        .iter()
        .filter(|a| a.external_ref.is_none() && !placed_assemblies.contains(&a.id))
        .map(|a| a.id)
        .collect();
    if unplaced_assemblies.len() == 1 && product.parts.iter().all(|p| placed_parts.contains(&p.id))
    {
        return Some(DirectRoot::Assembly(unplaced_assemblies[0]));
    }
    if product.assemblies.is_empty()
        && product.parts.len() == 1
        && product.parts[0].external_ref.is_none()
        && !placed_parts.contains(&product.parts[0].id)
    {
        return Some(DirectRoot::Part(product.parts[0].id));
    }
    None
}

struct RootAttachState<'a> {
    product: &'a QifProduct,
    component_by_id: &'a BTreeMap<u64, &'a xml::QifComponent>,
    part_ids: &'a BTreeSet<u64>,
    assembly_ids: &'a BTreeSet<u64>,
    placed_parts: &'a BTreeSet<u64>,
    placed_assemblies: &'a BTreeSet<u64>,
    owned_components: &'a mut BTreeSet<u64>,
    defs_by_id: &'a mut BTreeMap<ProductDefinitionId, ProductDefinition>,
    occurrences: &'a mut Vec<Occurrence>,
    mm_per_unit: f64,
    losses: &'a mut Vec<LossNote>,
}

fn attach_to_synthesized_root(state: &mut RootAttachState<'_>) {
    let root_id = ids::document();
    if let Some(RootProductRef::Component(comp_id)) = state.product.root_ref {
        if let Some(comp) = state.component_by_id.get(&comp_id) {
            if state.owned_components.insert(comp_id) {
                if let Some(proto_id) = resolve_component_prototype(
                    comp,
                    state.part_ids,
                    state.assembly_ids,
                    state.losses,
                ) {
                    let transform = resolve_component_transform(
                        comp,
                        state.product,
                        state.mm_per_unit,
                        state.losses,
                    );
                    let occ_id = ids::component_occurrence(comp.id);
                    let mut occ = Occurrence::new(occ_id.clone(), proto_id, transform);
                    occ.name.clone_from(&comp.name);
                    occ.visible = comp.hidden.map(|hidden| !hidden);
                    if let Some(root_def) = state.defs_by_id.get_mut(&root_id) {
                        root_def.occurrences.push(occ_id);
                        state.occurrences.push(occ);
                    }
                    return;
                }
            }
        } else {
            state
                .losses
                .push(QifLossCode::ProductReferenceUnresolved.note(format!(
                    "QIF RootComponent references missing Component id={comp_id}"
                )));
        }
    }

    for asm in &state.product.assemblies {
        if state.placed_assemblies.contains(&asm.id) {
            continue;
        }
        let occ_id = ids::root_occurrence("assembly", asm.id);
        let occ = Occurrence::new(occ_id.clone(), ids::assembly(asm.id), None);
        if let Some(root_def) = state.defs_by_id.get_mut(&root_id) {
            root_def.occurrences.push(occ_id);
            state.occurrences.push(occ);
        }
    }
    for part in &state.product.parts {
        if state.placed_parts.contains(&part.id) {
            continue;
        }
        let occ_id = ids::root_occurrence("part", part.id);
        let occ = Occurrence::new(occ_id.clone(), ids::part(part.id), None);
        if let Some(root_def) = state.defs_by_id.get_mut(&root_id) {
            root_def.occurrences.push(occ_id);
            state.occurrences.push(occ);
        }
    }
}

fn resolve_component_prototype(
    comp: &xml::QifComponent,
    part_ids: &BTreeSet<u64>,
    assembly_ids: &BTreeSet<u64>,
    losses: &mut Vec<LossNote>,
) -> Option<ProductDefinitionId> {
    match comp.target {
        Some(ComponentTarget::Part(pid)) if part_ids.contains(&pid) => Some(ids::part(pid)),
        Some(ComponentTarget::Assembly(aid)) if assembly_ids.contains(&aid) => {
            Some(ids::assembly(aid))
        }
        Some(ComponentTarget::Part(pid)) => {
            losses.push(QifLossCode::ProductReferenceUnresolved.note(format!(
                "QIF Component id={} references missing Part id={pid}",
                comp.id
            )));
            None
        }
        Some(ComponentTarget::Assembly(aid)) => {
            losses.push(QifLossCode::ProductReferenceUnresolved.note(format!(
                "QIF Component id={} references missing Assembly id={aid}",
                comp.id
            )));
            None
        }
        None => {
            losses.push(QifLossCode::ProductReferenceUnresolved.note(format!(
                "QIF Component id={} declares neither Part nor Assembly target",
                comp.id
            )));
            None
        }
    }
}

fn resolve_component_transform(
    comp: &xml::QifComponent,
    product: &QifProduct,
    mm_per_unit: f64,
    losses: &mut Vec<LossNote>,
) -> Option<Transform> {
    if comp.invalid_inline_transform {
        losses.push(QifLossCode::TransformInvalid.note(format!(
            "QIF Component id={} carries an invalid inline transform",
            comp.id
        )));
        return None;
    }
    if let Some(raw) = &comp.inline_transform {
        return convert_transform(raw, mm_per_unit, comp.id, losses);
    }
    let tid = comp.transform_id?;
    if product.invalid_transform_ids.contains(&tid) {
        losses.push(QifLossCode::TransformInvalid.note(format!(
            "QIF Component id={} references malformed Transform id={tid}",
            comp.id
        )));
        return None;
    }
    let Some(raw) = product.transforms.get(&tid) else {
        losses.push(QifLossCode::TransformInvalid.note(format!(
            "QIF Component id={} references missing Transform id={tid}",
            comp.id
        )));
        return None;
    };
    convert_transform(raw, mm_per_unit, comp.id, losses)
}

fn convert_transform(
    raw: &RawTransform,
    mm_per_unit: f64,
    comp_id: u64,
    losses: &mut Vec<LossNote>,
) -> Option<Transform> {
    let rows = [
        [
            raw.linear[0][0],
            raw.linear[0][1],
            raw.linear[0][2],
            raw.origin[0] * mm_per_unit,
        ],
        [
            raw.linear[1][0],
            raw.linear[1][1],
            raw.linear[1][2],
            raw.origin[1] * mm_per_unit,
        ],
        [
            raw.linear[2][0],
            raw.linear[2][1],
            raw.linear[2][2],
            raw.origin[2] * mm_per_unit,
        ],
    ];
    let Some(transform) = Transform::affine(rows) else {
        losses.push(QifLossCode::TransformInvalid.note(format!(
            "QIF Component id={comp_id} transform contains non-finite coefficients after unit scaling"
        )));
        return None;
    };
    Some(transform)
}

fn creates_cycle(
    edges: &BTreeMap<ProductDefinitionId, Vec<ProductDefinitionId>>,
    owner: &ProductDefinitionId,
    target: &ProductDefinitionId,
) -> bool {
    if owner == target {
        return true;
    }
    let mut visited = BTreeSet::new();
    let mut stack = vec![target.clone()];
    while let Some(node) = stack.pop() {
        if &node == owner {
            return true;
        }
        if !visited.insert(node.clone()) {
            continue;
        }
        if let Some(children) = edges.get(&node) {
            stack.extend(children.iter().cloned());
        }
    }
    false
}

fn build_surface_owner_map(
    product: &QifProduct,
    internal_defs: &BTreeSet<ProductDefinitionId>,
) -> BTreeMap<u64, ProductDefinitionId> {
    let mut body_owner: BTreeMap<u64, ProductDefinitionId> = BTreeMap::new();
    for part in &product.parts {
        let def_id = ids::part(part.id);
        if !internal_defs.contains(&def_id) {
            continue;
        }
        for &body_id in &part.body_ids {
            body_owner.entry(body_id).or_insert_with(|| def_id.clone());
        }
    }
    for asm in &product.assemblies {
        let def_id = ids::assembly(asm.id);
        if !internal_defs.contains(&def_id) {
            continue;
        }
        for &body_id in &asm.body_ids {
            body_owner.entry(body_id).or_insert_with(|| def_id.clone());
        }
    }

    let mut surface_owner: BTreeMap<u64, ProductDefinitionId> = BTreeMap::new();
    for (body_id, owner) in &body_owner {
        if let Some(shells) = product.body_shells.get(body_id) {
            for shell_id in shells {
                if let Some(faces) = product.shell_faces.get(shell_id) {
                    for face_id in faces {
                        if let Some(&surface_id) = product.face_surface.get(face_id) {
                            surface_owner
                                .entry(surface_id)
                                .or_insert_with(|| owner.clone());
                        }
                    }
                }
            }
        }
        if let Some(faces) = product.body_faces.get(body_id) {
            for face_id in faces {
                if let Some(&surface_id) = product.face_surface.get(face_id) {
                    surface_owner
                        .entry(surface_id)
                        .or_insert_with(|| owner.clone());
                }
            }
        }
    }
    surface_owner
}

fn build_point_cloud_owner_map(
    product: &QifProduct,
    internal_defs: &BTreeSet<ProductDefinitionId>,
) -> BTreeMap<u64, ProductDefinitionId> {
    let mut owners = BTreeMap::new();
    for part in &product.parts {
        let def_id = ids::part(part.id);
        if !internal_defs.contains(&def_id) {
            continue;
        }
        for &cloud_id in &part.point_cloud_ids {
            owners.entry(cloud_id).or_insert_with(|| def_id.clone());
        }
    }
    owners
}

fn lower_meshes(
    product: &QifProduct,
    mm_per_unit: f64,
    root_def_id: &ProductDefinitionId,
    surface_owner: &BTreeMap<u64, ProductDefinitionId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> (BTreeSet<u64>, BTreeSet<u64>) {
    let surface_by_id: BTreeMap<u64, &QifSurfaceMesh> = product
        .surface_meshes
        .iter()
        .map(|mesh| (mesh.id, mesh))
        .collect();
    let mut consumed_surface_ids: BTreeSet<u64> = BTreeSet::new();
    let mut emitted_surface_meshes: BTreeSet<u64> = BTreeSet::new();
    let mut emitted_face_meshes: BTreeSet<u64> = BTreeSet::new();

    for mesh in &product.surface_meshes {
        if mesh.has_binary_vertices || mesh.has_binary_triangles {
            let detail = if mesh.binary_pending_reasons.is_empty() {
                "stores binary vertex/triangle arrays that are not decoded".to_owned()
            } else {
                mesh.binary_pending_reasons.join("; ")
            };
            losses.push(
                QifLossCode::BinaryMeshPending
                    .note(format!("QIF SurfaceMesh id={} {detail}", mesh.id)),
            );
            continue;
        }
        if !mesh.binary_pending_reasons.is_empty() {
            losses.push(QifLossCode::BinaryMeshPending.note(format!(
                "QIF SurfaceMesh id={} {}",
                mesh.id,
                mesh.binary_pending_reasons.join("; ")
            )));
        }
        if !mesh.binary_invalid_reasons.is_empty() {
            losses.push(QifLossCode::MeshInvalid.note(format!(
                "QIF SurfaceMesh id={} {}",
                mesh.id,
                mesh.binary_invalid_reasons.join("; ")
            )));
            continue;
        }
        if mesh.triangles.is_empty() {
            // Triangles may be supplied by referencing FaceMesh records.
            continue;
        }
        let owner = surface_owner
            .get(&mesh.id)
            .cloned()
            .unwrap_or_else(|| root_def_id.clone());
        if let Some(tess) = build_tessellation(
            MeshBuildInput {
                id: ids::surface_mesh(mesh.id),
                owner,
                name: mesh.name.as_deref(),
                vertices: &mesh.vertices,
                normals: &mesh.normals,
                triangles: &mesh.triangles,
                invalid_data: mesh.invalid_data,
                mm_per_unit,
                kind: "SurfaceMesh",
                qif_id: mesh.id,
            },
            losses,
        ) {
            consumed_surface_ids.insert(mesh.id);
            emitted_surface_meshes.insert(mesh.id);
            ir.model.tessellations.push(tess);
        }
    }

    for face_mesh in &product.face_meshes {
        if face_mesh.has_binary_triangles {
            let detail = if face_mesh.binary_pending_reasons.is_empty() {
                "stores binary triangle arrays that are not decoded".to_owned()
            } else {
                face_mesh.binary_pending_reasons.join("; ")
            };
            losses.push(
                QifLossCode::BinaryMeshPending
                    .note(format!("QIF FaceMesh id={} {detail}", face_mesh.id)),
            );
            continue;
        }
        if !face_mesh.binary_invalid_reasons.is_empty() {
            losses.push(QifLossCode::MeshInvalid.note(format!(
                "QIF FaceMesh id={} {}",
                face_mesh.id,
                face_mesh.binary_invalid_reasons.join("; ")
            )));
            continue;
        }
        if face_mesh.triangles.is_empty() {
            continue;
        }
        let Some(surface_id) = face_mesh.surface_id else {
            losses.push(QifLossCode::MeshInvalid.note(format!(
                "QIF FaceMesh id={} declares triangles without a referencing SurfaceMesh",
                face_mesh.id
            )));
            continue;
        };
        if consumed_surface_ids.contains(&surface_id) {
            continue;
        }
        let Some(surface) = surface_by_id.get(&surface_id) else {
            losses.push(QifLossCode::MeshInvalid.note(format!(
                "QIF FaceMesh id={} references missing SurfaceMesh id={surface_id}",
                face_mesh.id
            )));
            continue;
        };
        if surface.has_binary_vertices {
            losses.push(QifLossCode::BinaryMeshPending.note(format!(
                "QIF FaceMesh id={} references SurfaceMesh id={surface_id} with binary vertices",
                face_mesh.id
            )));
            continue;
        }
        let owner = surface_owner
            .get(&surface_id)
            .cloned()
            .unwrap_or_else(|| root_def_id.clone());
        let name = face_mesh.name.as_deref().or(surface.name.as_deref());
        if let Some(tess) = build_tessellation(
            MeshBuildInput {
                id: ids::face_mesh(face_mesh.id),
                owner,
                name,
                vertices: &surface.vertices,
                normals: &surface.normals,
                triangles: &face_mesh.triangles,
                invalid_data: face_mesh.invalid_data || surface.invalid_data,
                mm_per_unit,
                kind: "FaceMesh",
                qif_id: face_mesh.id,
            },
            losses,
        ) {
            emitted_face_meshes.insert(face_mesh.id);
            ir.model.tessellations.push(tess);
        }
    }

    (emitted_surface_meshes, emitted_face_meshes)
}

struct MeshBuildInput<'a> {
    id: cadmpeg_ir::ids::TessellationId,
    owner: ProductDefinitionId,
    name: Option<&'a str>,
    vertices: &'a [[f64; 3]],
    normals: &'a [[f64; 3]],
    triangles: &'a [[u32; 3]],
    invalid_data: bool,
    mm_per_unit: f64,
    kind: &'static str,
    qif_id: u64,
}

fn build_tessellation(
    input: MeshBuildInput<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<Tessellation> {
    if input.invalid_data || input.vertices.is_empty() || input.triangles.is_empty() {
        losses.push(QifLossCode::MeshInvalid.note(format!(
            "QIF {} id={} has invalid or empty vertex/triangle data and was omitted",
            input.kind, input.qif_id
        )));
        return None;
    }

    let mut scaled_vertices = Vec::with_capacity(input.vertices.len());
    for &[x, y, z] in input.vertices {
        let sx = x * input.mm_per_unit;
        let sy = y * input.mm_per_unit;
        let sz = z * input.mm_per_unit;
        if !(sx.is_finite() && sy.is_finite() && sz.is_finite()) {
            losses.push(QifLossCode::MeshInvalid.note(format!(
                "QIF {} id={} produced non-finite coordinates after unit scaling",
                input.kind, input.qif_id
            )));
            return None;
        }
        scaled_vertices.push(Point3::new(sx, sy, sz));
    }

    let mesh = if !input.normals.is_empty() && input.normals.len() == input.vertices.len() {
        let shaded = scaled_vertices
            .into_iter()
            .zip(input.normals.iter())
            .map(|(position, &[nx, ny, nz])| ShadedVertex {
                position,
                normal: Vector3::new(nx, ny, nz),
            })
            .collect();
        TessellationMesh::ShadedList {
            vertices: shaded,
            triangles: input.triangles.to_vec(),
        }
    } else {
        if !input.normals.is_empty() {
            losses.push(QifLossCode::MeshInvalid.note(format!(
                "QIF {} id={} normal count ({}) differs from vertex count ({}); omitting shading normals",
                input.kind,
                input.qif_id,
                input.normals.len(),
                input.vertices.len()
            )));
        }
        TessellationMesh::List {
            vertices: scaled_vertices,
            triangles: input.triangles.to_vec(),
        }
    };

    let mut tess = match Tessellation::new(input.id, mesh, Vec::new()) {
        Ok(tess) => tess,
        Err(error) => {
            losses.push(QifLossCode::MeshInvalid.note(format!(
                "QIF {} id={} failed mesh validation: {error}",
                input.kind, input.qif_id
            )));
            return None;
        }
    };
    let clean_name = input.name.and_then(NonBlankString::new);
    tess.of = Meshed::Definition {
        definition: input.owner,
        name: clean_name,
        color: None,
        visible: None,
    };
    Some(tess)
}

fn lower_point_clouds(
    product: &QifProduct,
    mm_per_unit: f64,
    root_def_id: &ProductDefinitionId,
    point_cloud_owner: &BTreeMap<u64, ProductDefinitionId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for cloud in &product.point_clouds {
        if let Some(lowered) =
            build_point_cloud(cloud, mm_per_unit, root_def_id, point_cloud_owner, losses)
        {
            ir.model.point_clouds.push(lowered);
        }
    }
}

fn build_point_cloud(
    cloud: &QifPointCloud,
    mm_per_unit: f64,
    root_def_id: &ProductDefinitionId,
    point_cloud_owner: &BTreeMap<u64, ProductDefinitionId>,
    losses: &mut Vec<LossNote>,
) -> Option<PointCloud> {
    if cloud.invalid_data || cloud.positions.is_empty() {
        losses.push(QifLossCode::PointCloudInvalid.note(format!(
            "QIF PointCloud id={} has invalid or empty point coordinates and was omitted",
            cloud.id
        )));
        return None;
    }

    let mut positions = Vec::with_capacity(cloud.positions.len());
    for &[x, y, z] in &cloud.positions {
        let Some(point) = FinitePoint3::new(Point3::new(
            x * mm_per_unit,
            y * mm_per_unit,
            z * mm_per_unit,
        )) else {
            losses.push(QifLossCode::PointCloudInvalid.note(format!(
                "QIF PointCloud id={} produced non-finite coordinates after unit scaling",
                cloud.id
            )));
            return None;
        };
        positions.push(point);
    }

    let normals = if cloud.normals.is_empty() {
        Vec::new()
    } else if cloud.normals.len() == positions.len() {
        let mut admitted = Vec::with_capacity(cloud.normals.len());
        for &[nx, ny, nz] in &cloud.normals {
            let Some(vec) = FiniteVector3::new(Vector3::new(nx, ny, nz)) else {
                losses.push(QifLossCode::PointCloudInvalid.note(format!(
                    "QIF PointCloud id={} contains non-finite normals; omitting normals",
                    cloud.id
                )));
                admitted.clear();
                break;
            };
            admitted.push(vec);
        }
        admitted
    } else {
        losses.push(QifLossCode::PointCloudInvalid.note(format!(
            "QIF PointCloud id={} normal count ({}) differs from point count ({}); omitting normals",
            cloud.id,
            cloud.normals.len(),
            positions.len()
        )));
        Vec::new()
    };

    let definition = point_cloud_owner
        .get(&cloud.id)
        .cloned()
        .unwrap_or_else(|| root_def_id.clone());
    let name = cloud.name.as_deref().and_then(NonBlankString::new);
    Some(PointCloud {
        name,
        positions,
        normals,
        ..PointCloud::new(ids::point_cloud(cloud.scope, cloud.id), definition)
    })
}

fn record_document_attributes(
    doc: &QifDocument,
    mm_per_unit: f64,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(version) = &doc.version_qif {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.version"),
            version.clone(),
        );
    }
    if let Some(id_max) = &doc.id_max {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.id_max"),
            id_max.clone(),
        );
    }
    if let Some(qpid) = &doc.qpid {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.qpid"),
            qpid.clone(),
        );
    }
    if let Some(app) = &doc.header.application_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.application"),
            app.clone(),
        );
    }
    if let Some(org) = &doc.header.application_organization {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.application_org"),
            org.clone(),
        );
    }
    if let Some(addon) = &doc.header.application_addon_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.application_addon"),
            addon.clone(),
        );
    }
    if let Some(author) = &doc.header.author_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.author"),
            author.clone(),
        );
    }
    if let Some(author_org) = &doc.header.author_organization {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.author_org"),
            author_org.clone(),
        );
    }
    if let Some(source_app) = &doc.header.application_source_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.application_source"),
            source_app.clone(),
        );
    }
    if let Some(desc) = &doc.header.description {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.description"),
            desc.clone(),
        );
    }
    if let Some(scope) = &doc.header.scope {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.scope"),
            scope.clone(),
        );
    }
    if let Some(ts) = doc
        .header
        .timestamp
        .as_ref()
        .or(doc.version_time_created.as_ref())
    {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.timestamp"),
            ts.clone(),
        );
    }
    if doc.standards_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.standards_count"),
            doc.standards_count.to_string(),
        );
    }
    if !doc.standard_names.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.standards"),
            doc.standard_names.join(","),
        );
    }
    if let Some(unit) = &doc.units.linear_unit_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.linear_unit"),
            unit.clone(),
        );
    }
    if doc.units.linear_declared {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.linear_mm_per_unit"),
            format!("{mm_per_unit}"),
        );
    }
    if let Some(unit) = &doc.units.angular_unit_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.angular_unit"),
            unit.clone(),
        );
    }
    if doc.units.other_units_present {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.other_units_present"),
            "true".to_owned(),
        );
    }

    let p = &doc.product;
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.part_count"),
        u64_from_index(p.parts.len()),
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.assembly_count"),
        u64_from_index(p.assemblies.len()),
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.component_count"),
        u64_from_index(p.components.len()),
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.vertex_count"),
        p.vertex_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.edge_count"),
        p.edge_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.loop_count"),
        p.loop_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.face_count"),
        p.face_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.face_mesh_count"),
        p.face_mesh_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.shell_count"),
        p.shell_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.body_count"),
        p.body_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.point_count"),
        p.point_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.curve12_count"),
        p.curve12_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.curve13_count"),
        p.curve13_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.surface_exact_count"),
        p.surface_exact_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.surface_mesh_count"),
        p.surface_mesh_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.point_cloud_count"),
        u64_from_index(p.point_clouds.len()),
    );
    if !p.surface_kinds.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.surface_kinds"),
            format_count_map(&p.surface_kinds),
        );
    }

    let pmi = &doc.pmi;
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.datum_definition_count"),
        pmi.datum_definition_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.datum_reference_frame_count"),
        pmi.datum_reference_frame_count,
    );
    if !pmi.datum_labels.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.datum_labels"),
            pmi.datum_labels.join(","),
        );
    }
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.feature_definition_count"),
        pmi.feature_definition_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.feature_nominal_count"),
        pmi.feature_nominal_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.feature_item_count"),
        pmi.feature_item_count,
    );
    if !pmi.feature_types.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.feature_types"),
            format_count_map(&pmi.feature_types),
        );
    }
    if let Some(std_name) = &pmi.formal_standard {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.formal_standard"),
            std_name.clone(),
        );
    }
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.characteristic_definition_count"),
        pmi.characteristic_definition_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.characteristic_nominal_count"),
        pmi.characteristic_nominal_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.characteristic_item_count"),
        pmi.characteristic_item_count,
    );
    if !pmi.characteristic_types.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.characteristic_types"),
            format_count_map(&pmi.characteristic_types),
        );
    }

    let m = &doc.metrology;
    if m.has_plan() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.plan_present"),
            "true".to_owned(),
        );
    }
    if m.has_results() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("qif.results_present"),
            "true".to_owned(),
        );
    }
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.measured_feature_count"),
        m.measured_feature_count,
    );
    record_u64_attr(
        attributes,
        cadmpeg_core::nonblank_const!("qif.measured_characteristic_count"),
        m.measured_characteristic_count,
    );
}

fn record_u64_attr(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: u64,
) {
    if value > 0 {
        insert_attribute(attributes, key, value.to_string());
    }
}

fn format_count_map(map: &BTreeMap<String, u64>) -> String {
    map.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn emit_pending_losses(
    doc: &QifDocument,
    brep_result: &crate::brep_lower::BrepLowerResult,
    pmi_result: &crate::pmi_lower::PmiLowerResult,
    losses: &mut Vec<LossNote>,
) {
    let p = &doc.product;
    if p.appearances.unread > 0 {
        losses.push(QifLossCode::AppearanceUnreadable.note(format!(
            "{} <Color> or <Transparency> value(s) do not read and are left out",
            p.appearances.unread
        )));
    }
    let has_exact_brep_inventory = p.surface_exact_count > 0
        || p.curve12_count > 0
        || p.curve13_count > 0
        || p.face_count > 0
        || p.edge_count > 0
        || p.vertex_count > 0
        || (p.body_count > 0 && p.surface_mesh_count == 0 && p.face_mesh_count == 0);
    if !brep_result.unlowered_reasons.is_empty() {
        let preview = brep_result
            .unlowered_reasons
            .iter()
            .take(4)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        losses.push(QifLossCode::BrepDecodePending.note(format!(
            "QIF exact B-rep contains {} unlowered element(s): {preview}",
            brep_result.unlowered_reasons.len()
        )));
    } else if has_exact_brep_inventory && doc.exact_brep.is_empty() {
        losses.push(QifLossCode::BrepDecodePending.note(format!(
            "QIF exact B-rep geometry and topology ({} body(ies), {} face(s), {} exact surface(s), {} curve(s)) are not decoded into neutral B-rep",
            p.body_count,
            p.face_count,
            p.surface_exact_count,
            p.curve13_count
        )));
    }

    if !pmi_result.unlowered_reasons.is_empty() {
        let preview = pmi_result
            .unlowered_reasons
            .iter()
            .take(4)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        losses.push(QifLossCode::PmiDecodePending.note(format!(
            "QIF PMI/GD&T contains {} unlowered record(s): {preview}",
            pmi_result.unlowered_reasons.len()
        )));
    }

    let m = &doc.metrology;
    if !m.sections.is_empty() {
        let names = m.sections.iter().copied().collect::<Vec<_>>().join(",");
        losses.push(QifLossCode::MetrologyDecodePending.note(format!(
            "QIF metrology workflow sections ({names}) are not lowered into neutral process records"
        )));
    }
}
