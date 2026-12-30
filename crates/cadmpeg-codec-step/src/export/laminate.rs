// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 deterministic exporter and target-schema loss planning for
//! AP242 composite laminate stacks, validation properties, and E4
//! point/line/area composite instructions (`#5564`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::StepSchema;
use crate::laminate::{validate_laminate, StepLaminateInstructionGeometry, StepLaminateRecord};
use crate::loss::StepLossCode;
use crate::writer::{push_ref, push_refs, string, Ref, StepEmit};

const META_PREFIX: &str = "cadmpeg.laminate.v1:";

fn escape_field(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'%' | b';' | b'=' | b'\'' | b'\n' | b'\r' | b',' | b'|' | b':' => {
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 0x0f)]));
            }
            _ => out.push(char::from(byte)),
        }
    }
    out
}

fn fmt_vec3(v: &[f64; 3]) -> String {
    format!("{}:{}:{}", v[0], v[1], v[2])
}

fn fmt_mat4(m: &[f64; 16]) -> String {
    m.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(":")
}

fn fmt_list(items: &[String]) -> String {
    items
        .iter()
        .map(|s| escape_field(s))
        .collect::<Vec<_>>()
        .join("|")
}

fn emit_meta(emitter: &mut impl StepEmit, kind: &str, fields: &[(&str, String)]) -> Ref {
    let mut text = String::from(META_PREFIX);
    text.push_str(kind);
    text.push(':');
    for (idx, (k, v)) in fields.iter().enumerate() {
        if idx > 0 {
            text.push(';');
        }
        text.push_str(k);
        text.push('=');
        text.push_str(&escape_field(v));
    }
    emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
        out.push_str("'cadmpeg_laminate',");
        out.push_str(&string(&text));
    })
}

/// Loads laminate records from `native.step.laminate`.
pub(crate) fn load_records(namespace: Option<&NativeNamespace>) -> Vec<StepLaminateRecord> {
    let Some(arena) = namespace.and_then(|ns| ns.arenas().get(crate::native::LAMINATE_ARENA))
    else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|value| {
                    cadmpeg_core::serde_erase::json::from_value::<StepLaminateRecord>(value).ok()
                })
        })
        .collect()
}

fn diag_to_loss(code: &str, message: String) -> Option<LossNote> {
    let loss_code = match code {
        "laminate.missing-material" => StepLossCode::LaminateMissingMaterial,
        "laminate.missing-frame" => StepLossCode::LaminateMissingFrame,
        "laminate.unresolved-instruction" => StepLossCode::LaminateUnresolvedInstruction,
        "laminate.unsupported-placement" => StepLossCode::LaminateUnsupportedPlacement,
        "laminate.validation-mismatch" => StepLossCode::LaminateValidationMismatch,
        "laminate.instruction-reduced" => StepLossCode::LaminateInstructionReduced,
        "laminate.property-reduced" => StepLossCode::LaminatePropertyReduced,
        "laminate.schema-unavailable" => StepLossCode::LaminateSchemaUnavailable,
        "laminate.schema-mismatch" => StepLossCode::LaminateSchemaMismatch,
        _ => return None,
    };
    Some(loss_code.note(message))
}

/// Evaluates export losses and target-schema legality before writing.
///
/// Never widens a ply- or zone-scoped instruction to the whole panel: every
/// reduction is named explicitly by ID, scope, and target before export.
pub(crate) fn plan_losses(
    records: &[StepLaminateRecord],
    schema: StepSchema,
    refuse_lossy: bool,
) -> Result<Vec<LossNote>, CodecError> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let mut losses = Vec::new();
    let mut refusal_reasons = Vec::new();

    for record in records {
        if !schema.supports_laminate_tables() {
            let mut reduced = Vec::new();
            for ply in &record.plies {
                reduced.push(format!("ply:{}", ply.ply_id));
            }
            for core in &record.cores {
                reduced.push(format!("core:{}", core.core_id));
            }
            for piece in &record.ply_pieces {
                reduced.push(format!("piece:{}", piece.piece_id));
            }
            for zone in &record.zones {
                reduced.push(format!("zone:{}", zone.zone_id));
            }
            if record.validation_properties.is_some() {
                reduced.push(format!("validation_properties:{}", record.panel_id));
            }
            let msg = format!(
                "laminate stack '{}' cannot be carried natively in {} (requires AP242); reduced items: {}",
                record.panel_id,
                schema.id(),
                reduced.join(", ")
            );
            losses.push(StepLossCode::LaminateSchemaUnavailable.note(msg.clone()));
            refusal_reasons.push(msg);

            if record.validation_properties.is_some() {
                let prop_msg = format!(
                    "validation properties for panel '{}' reduced on export to {}",
                    record.panel_id,
                    schema.id()
                );
                losses.push(StepLossCode::LaminatePropertyReduced.note(prop_msg.clone()));
                refusal_reasons.push(prop_msg);
            }
        }

        if !schema.supports_e4_composite_instructions() && !record.instructions.is_empty() {
            for inst in &record.instructions {
                let target = inst
                    .target_ply_id
                    .as_deref()
                    .or(inst.target_zone_id.as_deref())
                    .unwrap_or(&record.panel_id);
                let msg = format!(
                    "E4 composite {} instruction '{}' ({}, scope={}, target='{}') cannot be emitted natively in {}; preserved as metadata without widening to panel",
                    inst.kind.label(),
                    inst.instruction_id,
                    inst.step_entity,
                    inst.scope.label(),
                    target,
                    schema.id()
                );
                losses.push(StepLossCode::LaminateInstructionReduced.note(msg.clone()));
                refusal_reasons.push(msg);
            }
        }

        for diag in validate_laminate(record) {
            if let Some(note) = diag_to_loss(&diag.code, diag.message.clone()) {
                losses.push(note);
                refusal_reasons.push(diag.message);
            }
        }
    }

    if refuse_lossy && !refusal_reasons.is_empty() {
        return Err(CodecError::InvalidInput(format!(
            "refusing lossy export of composite laminate to {}: {}",
            schema.id(),
            refusal_reasons.join("; ")
        )));
    }
    Ok(losses)
}

/// Emits deterministic AP242 laminate stack metadata into Part 21.
///
/// On target profiles lacking AP242 Edition 4 composite specification entities,
/// native E4 entity names (`POINT_ZONE_GIVEN_BY_POINT`, `GUIDE_CURVE`,
/// `FIBRE_ORIENTATION_TOLERANCE_REGION`) are never emitted illegally under an
/// earlier `FILE_SCHEMA`; instead, structured `cadmpeg.laminate.v1:` metadata
/// items carry the edited laminate stack and regional specification alongside
/// explicit `laminate.instruction-reduced` export loss notes.
pub(crate) fn emit_records(
    emitter: &mut impl StepEmit,
    records: &[StepLaminateRecord],
    schema: StepSchema,
) {
    if records.is_empty() || !schema.supports_laminate_tables() {
        return;
    }

    let mm_unit = emitter.emit_with("LENGTH_UNIT", |out| {
        out.push_str("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )");
    });
    let lam_ctx = emitter.emit_with("GEOMETRIC_REPRESENTATION_CONTEXT", |out| {
        out.push_str("( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((");
        push_ref(out, mm_unit);
        out.push_str(")) REPRESENTATION_CONTEXT('laminate_stack','3D') )");
    });

    for record in records {
        let mut rep_items: Vec<Ref> = Vec::new();
        let mut scope_fields = vec![
            ("scope", record.scope.clone()),
            ("panel", record.panel_id.clone()),
            ("name", record.panel_name.clone()),
        ];
        if let Some(rev) = record.source_revision.as_deref() {
            scope_fields.push(("rev", rev.to_owned()));
        }
        rep_items.push(emit_meta(emitter, "scope", &scope_fields));

        if let Some(frame) = &record.local_frame {
            rep_items.push(emit_meta(
                emitter,
                "frame",
                &[
                    ("id", frame.frame_id.clone()),
                    ("origin", fmt_vec3(&frame.origin_mm)),
                    ("ref", fmt_vec3(&frame.ref_axis)),
                    ("stack", fmt_vec3(&frame.stack_direction)),
                ],
            ));
        }

        for ply in &record.plies {
            let mut fields = vec![
                ("id", ply.ply_id.clone()),
                ("name", ply.name.clone()),
                ("angle", ply.orientation_deg.to_string()),
                ("t", ply.thickness_mm.to_string()),
            ];
            if let Some(m) = ply.material_ref.as_deref() {
                fields.push(("mat", m.to_owned()));
            }
            if let Some(f) = ply.orientation_frame_id.as_deref() {
                fields.push(("frame", f.to_owned()));
            }
            if let Some(s) = ply.stock_ref.as_deref() {
                fields.push(("stock", s.to_owned()));
            }
            if let Some(b) = ply.boundary_ref.as_deref() {
                fields.push(("bound", b.to_owned()));
            }
            if let Some(sup) = ply.support_surface_ref.as_deref() {
                fields.push(("surf", sup.to_owned()));
            }
            if let Some(a) = ply.applied_area_mm2 {
                fields.push(("area", a.to_string()));
            }
            if let Some(u) = ply.material_usage_kg {
                fields.push(("usage", u.to_string()));
            }
            rep_items.push(emit_meta(emitter, "ply", &fields));
        }

        for seq in &record.sequences {
            rep_items.push(emit_meta(
                emitter,
                "seq",
                &[
                    ("id", seq.sequence_id.clone()),
                    ("ord", seq.order_index.to_string()),
                    ("items", fmt_list(&seq.constituent_ids)),
                ],
            ));
        }

        for core in &record.cores {
            let mut fields = vec![
                ("id", core.core_id.clone()),
                ("name", core.name.clone()),
                ("t", core.thickness_mm.to_string()),
            ];
            if let Some(m) = core.material_ref.as_deref() {
                fields.push(("mat", m.to_owned()));
            }
            if let Some(d) = core.density_kg_m3 {
                fields.push(("dens", d.to_string()));
            }
            if let Some(c) = core.cell_size_mm {
                fields.push(("cell", c.to_string()));
            }
            if let Some(a) = core.applied_area_mm2 {
                fields.push(("area", a.to_string()));
            }
            if let Some(u) = core.material_usage_kg {
                fields.push(("usage", u.to_string()));
            }
            rep_items.push(emit_meta(emitter, "core", &fields));
        }

        for piece in &record.ply_pieces {
            let mut fields = vec![
                ("id", piece.piece_id.clone()),
                ("ply", piece.parent_ply_id.clone()),
            ];
            if let Some(b) = piece.boundary_ref.as_deref() {
                fields.push(("bound", b.to_owned()));
            }
            if let Some(a) = piece.applied_area_mm2 {
                fields.push(("area", a.to_string()));
            }
            if let Some(u) = piece.material_usage_kg {
                fields.push(("usage", u.to_string()));
            }
            rep_items.push(emit_meta(emitter, "piece", &fields));
        }

        for zone in &record.zones {
            let mut fields = vec![
                ("id", zone.zone_id.clone()),
                ("name", zone.name.clone()),
                ("active", fmt_list(&zone.active_ply_ids)),
                ("dropped", fmt_list(&zone.dropped_ply_ids)),
                ("stack", fmt_vec3(&zone.stack_direction)),
            ];
            if let Some(b) = zone.boundary_ref.as_deref() {
                fields.push(("bound", b.to_owned()));
            }
            if let Some(m) = zone.material_ref.as_deref() {
                fields.push(("mat", m.to_owned()));
            }
            if let Some(s) = zone.support_surface_ref.as_deref() {
                fields.push(("surf", s.to_owned()));
            }
            if let Some(t) = zone.nominal_thickness_mm {
                fields.push(("t", t.to_string()));
            }
            rep_items.push(emit_meta(emitter, "zone", &fields));
        }

        for occ in &record.occurrences {
            rep_items.push(emit_meta(
                emitter,
                "occ",
                &[
                    ("id", occ.occurrence_id.clone()),
                    ("panel", occ.panel_id.clone()),
                    ("m", fmt_mat4(&occ.transform)),
                ],
            ));
        }

        if let Some(vp) = &record.validation_properties {
            let mut fields = Vec::new();
            if let Some(t) = vp.total_thickness_mm {
                fields.push(("t", t.to_string()));
            }
            if let Some(c) = vp.ply_count {
                fields.push(("plies", c.to_string()));
            }
            if let Some(c) = vp.core_count {
                fields.push(("cores", c.to_string()));
            }
            if let Some(c) = vp.ply_piece_count {
                fields.push(("pieces", c.to_string()));
            }
            if let Some(a) = vp.applied_area_mm2 {
                fields.push(("area", a.to_string()));
            }
            if let Some(u) = vp.material_usage_kg {
                fields.push(("usage", u.to_string()));
            }
            if let Some(ed) = vp.declared_edition.as_deref() {
                fields.push(("ed", ed.to_owned()));
            }
            if !fields.is_empty() {
                rep_items.push(emit_meta(emitter, "vp", &fields));
            }
        }

        for inst in &record.instructions {
            let mut fields = vec![
                ("id", inst.instruction_id.clone()),
                ("kind", inst.kind.label().to_owned()),
                ("entity", inst.step_entity.clone()),
                ("scope", inst.scope.label().to_owned()),
                ("rev", inst.revision.clone()),
            ];
            if let Some(ply) = inst.target_ply_id.as_deref() {
                fields.push(("ply", ply.to_owned()));
            }
            if let Some(zone) = inst.target_zone_id.as_deref() {
                fields.push(("zone", zone.to_owned()));
            }
            if let Some(occ) = inst.occurrence_id.as_deref() {
                fields.push(("occ", occ.to_owned()));
            }
            match &inst.geometry {
                StepLaminateInstructionGeometry::Point { coords_mm } => {
                    fields.push(("pt", fmt_vec3(coords_mm)));
                }
                StepLaminateInstructionGeometry::Line { start_mm, end_mm } => {
                    fields.push(("p0", fmt_vec3(start_mm)));
                    fields.push(("p1", fmt_vec3(end_mm)));
                }
                StepLaminateInstructionGeometry::Area {
                    origin_mm,
                    width_mm,
                    height_mm,
                    area_mm2,
                } => {
                    fields.push(("orig", fmt_vec3(origin_mm)));
                    fields.push(("w", width_mm.to_string()));
                    fields.push(("h", height_mm.to_string()));
                    fields.push(("area", area_mm2.to_string()));
                }
            }
            if !inst.parameters.is_empty() {
                let packed = inst
                    .parameters
                    .iter()
                    .map(|(k, v)| format!("{}:{}", escape_field(k), escape_field(v)))
                    .collect::<Vec<_>>()
                    .join("|");
                fields.push(("params", packed));
            }
            rep_items.push(emit_meta(emitter, "inst", &fields));
        }

        emitter.emit_entity("REPRESENTATION", |out| {
            out.push_str(&string(&format!("laminate:{}", record.scope)));
            out.push(',');
            push_refs(out, &rep_items);
            out.push(',');
            push_ref(out, lam_ctx);
        });
    }
}
