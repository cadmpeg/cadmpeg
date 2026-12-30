// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 deterministic exporter and target-schema loss planning for
//! AP242 additive manufacturing build layouts (`#5574`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;

use crate::additive_manufacturing::{validate_additive_build, StepAdditiveManufacturingRecord};
use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::writer::{push_ref, push_refs, string, Ref, StepEmit};

const META_PREFIX: &str = "cadmpeg.additive.v1:";

fn escape_field(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'%' | b';' | b'=' | b'\'' | b'\n' | b'\r' => {
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 0x0f)]));
            }
            _ => out.push(char::from(byte)),
        }
    }
    out
}

fn fmt_real(value: f64) -> String {
    let text = value.to_string();
    if text.contains('.') || text.contains('e') || text.contains('E') {
        text
    } else {
        format!("{text}.0")
    }
}

fn fmt_vec2(v: &[f64; 2]) -> String {
    format!("{},{}", v[0], v[1])
}

fn fmt_vec3(v: &[f64; 3]) -> String {
    format!("{},{},{}", v[0], v[1], v[2])
}

fn fmt_mat4(m: &[f64; 16]) -> String {
    m.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn push_triple(out: &mut String, x: f64, y: f64, z: f64) {
    out.push_str(&fmt_real(x));
    out.push(',');
    out.push_str(&fmt_real(y));
    out.push(',');
    out.push_str(&fmt_real(z));
}

fn emit_axis2(emitter: &mut impl StepEmit, name: &str, m: &[f64; 16]) -> Ref {
    let origin = emitter.emit_entity("CARTESIAN_POINT", |out| {
        out.push_str("'origin',(");
        push_triple(out, m[3], m[7], m[11]);
        out.push(')');
    });
    let z = emitter.emit_entity("DIRECTION", |out| {
        out.push_str("'axis',(");
        push_triple(out, m[2], m[6], m[10]);
        out.push(')');
    });
    let x = emitter.emit_entity("DIRECTION", |out| {
        out.push_str("'ref_direction',(");
        push_triple(out, m[0], m[4], m[8]);
        out.push(')');
    });
    emitter.emit_entity("AXIS2_PLACEMENT_3D", |out| {
        out.push_str(&string(name));
        out.push(',');
        push_ref(out, origin);
        out.push(',');
        push_ref(out, z);
        out.push(',');
        push_ref(out, x);
    })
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
        out.push_str("'cadmpeg_additive',");
        out.push_str(&string(&text));
    })
}

/// Loads additive manufacturing records from `native.step.additive_manufacturing`.
pub(crate) fn load_records(
    namespace: Option<&NativeNamespace>,
) -> Vec<StepAdditiveManufacturingRecord> {
    let Some(arena) =
        namespace.and_then(|ns| ns.arenas().get(crate::native::ADDITIVE_MANUFACTURING_ARENA))
    else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|value| {
                    cadmpeg_core::serde_erase::json::from_value::<StepAdditiveManufacturingRecord>(
                        value,
                    )
                    .ok()
                })
        })
        .collect()
}

fn reduced_items(record: &StepAdditiveManufacturingRecord) -> Vec<String> {
    let mut items = Vec::new();
    for plate in &record.build_platforms {
        items.push(format!("platform:{}", plate.platform_id));
    }
    for placement in &record.build_placements {
        items.push(format!("placement:{}", placement.placement_id));
    }
    for support in &record.support_relationships {
        items.push(format!("support:{}", support.support_id));
    }
    if record.process_metadata.is_some() {
        items.push(format!("process:{}", record.setup_id));
    }
    items
}

/// Evaluates export losses and target-schema legality before writing.
///
/// On target profiles lacking AP242 Edition 3/4 additive build setup entities
/// (`AP203`, `AP214`, `AP242-E1`, `AP242-E2`), emits
/// `additive.schema-unavailable` and `additive.setup-reduced` notes naming the
/// affected build setup objects. When `refuse_lossy` is `true`, returns `Err`
/// naming all lossy items.
pub(crate) fn plan_losses(
    records: &[StepAdditiveManufacturingRecord],
    schema: StepSchema,
    refuse_lossy: bool,
) -> Result<Vec<LossNote>, CodecError> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let mut losses = Vec::new();
    let mut refusal_reasons = Vec::new();

    for record in records {
        if !schema.supports_additive_manufacturing() {
            let reduced = reduced_items(record);
            let msg = format!(
                "additive manufacturing setup '{}' cannot be carried losslessly in {} (requires AP242-E3 or AP242-E4); reduced items: {}",
                record.setup_id,
                schema.id(),
                reduced.join(", ")
            );
            losses.push(StepLossCode::AdditiveSchemaUnavailable.note(msg.clone()));
            refusal_reasons.push(msg);

            let reduced_msg = format!(
                "additive setup '{}' reduced on export to {}: dropped {}",
                record.setup_id,
                schema.id(),
                reduced.join(", ")
            );
            losses.push(StepLossCode::AdditiveSetupReduced.note(reduced_msg));
        }

        for diag in validate_additive_build(record) {
            let code = match diag.code.as_str() {
                "additive.missing-placement-target" => StepLossCode::AdditiveMissingPlacementTarget,
                "additive.ambiguous-support-target" => StepLossCode::AdditiveAmbiguousSupportTarget,
                "additive.shape-role-conflated" => StepLossCode::AdditiveShapeRoleConflated,
                "additive.setup-reduced" => StepLossCode::AdditiveSetupReduced,
                "additive.schema-unavailable" => StepLossCode::AdditiveSchemaUnavailable,
                "additive.schema-mismatch" => StepLossCode::AdditiveSchemaMismatch,
                _ => continue,
            };
            losses.push(code.note(diag.message.clone()));
            refusal_reasons.push(diag.message);
        }
    }

    if refuse_lossy && !refusal_reasons.is_empty() {
        return Err(CodecError::InvalidInput(format!(
            "refusing lossy export of additive manufacturing build layout to {}: {}",
            schema.id(),
            refusal_reasons.join("; ")
        )));
    }
    Ok(losses)
}

/// Emits AP242 additive manufacturing build layout records as fresh
/// deterministic Part 21 entities on legal target schemas (`AP242-E3`).
pub(crate) fn emit_records(
    emitter: &mut impl StepEmit,
    records: &[StepAdditiveManufacturingRecord],
    schema: StepSchema,
) {
    if records.is_empty() || !schema.supports_additive_manufacturing() {
        return;
    }

    let mm_unit = emitter.emit_with("LENGTH_UNIT", |out| {
        out.push_str("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )");
    });
    let additive_ctx = emitter.emit_with("GEOMETRIC_REPRESENTATION_CONTEXT", |out| {
        out.push_str("( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((");
        push_ref(out, mm_unit);
        out.push_str(")) REPRESENTATION_CONTEXT('additive_build','3D') )");
    });

    for record in records {
        let mut rep_items: Vec<Ref> = Vec::new();
        let setup_ref = emitter.emit_entity("ADDITIVE_MANUFACTURING_SETUP", |out| {
            out.push_str(&string(&record.setup_id));
            out.push_str(",'additive build setup'");
        });
        rep_items.push(emit_meta(
            emitter,
            "scope",
            &[
                ("scope", record.scope.clone()),
                ("setup", record.setup_id.clone()),
            ],
        ));

        for def in &record.product_definitions {
            let mut fields = vec![
                ("id", def.product_id.clone()),
                ("name", def.name.clone()),
                ("rev", def.source_revision.clone()),
                ("dim", fmt_vec3(&def.nominal_dimensions_mm)),
                ("link", def.design_link.clone()),
            ];
            if let Some(exact) = &def.exact_shape_ref {
                fields.push(("exact_id", exact.shape_id.clone()));
                fields.push(("exact_role", exact.role.label().to_owned()));
                fields.push(("exact_ref", exact.representation_ref.clone()));
                if let Some(fmt) = exact.format_note.as_deref() {
                    fields.push(("exact_fmt", fmt.to_owned()));
                }
            }
            if let Some(tess) = &def.tessellated_shape_ref {
                fields.push(("tess_id", tess.shape_id.clone()));
                fields.push(("tess_role", tess.role.label().to_owned()));
                fields.push(("tess_ref", tess.representation_ref.clone()));
                if let Some(fmt) = tess.format_note.as_deref() {
                    fields.push(("tess_fmt", fmt.to_owned()));
                }
            }
            rep_items.push(emit_meta(emitter, "prod", &fields));
        }

        for plate in &record.build_platforms {
            let plate_frame = emit_axis2(emitter, &plate.platform_id, &plate.placement);
            rep_items.push(plate_frame);
            emitter.emit_entity("ADDITIVE_MANUFACTURING_BUILD_PLATE_RELATIONSHIP", |out| {
                out.push_str(&string(&plate.platform_id));
                out.push_str(",'process_resource',");
                push_ref(out, setup_ref);
                out.push(',');
                push_ref(out, plate_frame);
            });
            let mut fields = vec![
                ("id", plate.platform_id.clone()),
                ("name", plate.name.clone()),
                ("role", plate.resource_role.label().to_owned()),
                ("dim", fmt_vec2(&plate.dimensions_mm)),
                ("m", fmt_mat4(&plate.placement)),
            ];
            if let Some(mat) = plate.material_spec.as_deref() {
                fields.push(("mat", mat.to_owned()));
            }
            if let Some(surf) = plate.surface_finish.as_deref() {
                fields.push(("surf", surf.to_owned()));
            }
            rep_items.push(emit_meta(emitter, "plate", &fields));
        }

        let mut placement_refs: BTreeMapRef = BTreeMapRef::new();
        for placement in &record.build_placements {
            let frame_ref = emit_axis2(emitter, &placement.placement_id, &placement.transform);
            rep_items.push(frame_ref);
            placement_refs.insert(placement.placement_id.clone(), frame_ref);
            emitter.emit_entity(
                "ADDITIVE_MANUFACTURING_SETUP_WORKPIECE_RELATIONSHIP",
                |out| {
                    out.push_str(&string(&placement.placement_id));
                    out.push_str(",'workpiece_placement',");
                    push_ref(out, setup_ref);
                    out.push(',');
                    push_ref(out, frame_ref);
                },
            );
            emitter.emit_entity("ADDITIVE_MANUFACTURING_SETUP_RELATIONSHIP", |out| {
                out.push_str(&string(&format!("rel_{}", placement.placement_id)));
                out.push_str(",'build_setup_link',");
                push_ref(out, setup_ref);
                out.push(',');
                push_ref(out, frame_ref);
            });
            let mut fields = vec![
                ("id", placement.placement_id.clone()),
                ("prod", placement.product_id.clone()),
                ("m", fmt_mat4(&placement.transform)),
                ("orient", fmt_vec3(&placement.build_orientation_deg)),
                ("rev", placement.source_revision.clone()),
            ];
            if let Some(plate_id) = placement.platform_id.as_deref() {
                fields.push(("plate", plate_id.to_owned()));
            }
            rep_items.push(emit_meta(emitter, "place", &fields));
        }

        for support in &record.support_relationships {
            let target_ref = placement_refs
                .get(&support.target_placement_id)
                .copied()
                .unwrap_or(setup_ref);
            let geom_item = emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                out.push_str(&string(&support.geometry_ref));
                out.push_str(",'support_geometry'");
            });
            rep_items.push(geom_item);
            emitter.emit_entity(
                "ADDITIVE_MANUFACTURING_SUPPORT_STRUCTURE_GEOMETRY_RELATIONSHIP",
                |out| {
                    out.push_str(&string(&support.support_id));
                    out.push_str(",'process_resource',");
                    push_ref(out, geom_item);
                    out.push(',');
                    push_ref(out, target_ref);
                },
            );
            let mut fields = vec![
                ("id", support.support_id.clone()),
                ("role", support.support_role.label().to_owned()),
                ("geom", support.geometry_ref.clone()),
                ("target", support.target_placement_id.clone()),
                ("resource", support.resource_role.label().to_owned()),
            ];
            if let Some(notes) = support.notes.as_deref() {
                fields.push(("notes", notes.to_owned()));
            }
            rep_items.push(emit_meta(emitter, "support", &fields));
        }

        if let Some(meta) = &record.process_metadata {
            emitter.emit_entity("ADDITIVE_MANUFACTURING_FEATURE", |out| {
                out.push_str(&string(&meta.process_type));
                out.push_str(",'additive_process_feature'");
            });
            let mut fields = vec![("type", meta.process_type.clone())];
            if let Some(layer) = meta.layer_thickness_mm {
                fields.push(("layer", layer.to_string()));
            }
            if let Some(mat) = meta.material_spec.as_deref() {
                fields.push(("mat", mat.to_owned()));
            }
            if let Some(notes) = meta.notes.as_deref() {
                fields.push(("notes", notes.to_owned()));
            }
            rep_items.push(emit_meta(emitter, "proc", &fields));
        }

        emitter.emit_entity("REPRESENTATION", |out| {
            out.push_str(&string(&format!("additive:{}", record.scope)));
            out.push(',');
            push_refs(out, &rep_items);
            out.push(',');
            push_ref(out, additive_ctx);
        });
    }
}

type BTreeMapRef = std::collections::BTreeMap<String, Ref>;
