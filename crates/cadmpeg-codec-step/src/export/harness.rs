// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 deterministic exporter and target-schema loss planning for
//! AP242 electrical wire harness definitions, connector occurrences, contacts,
//! physical route segments, wires, supplied cut lengths, and groupings (`#5573`).

use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::StepSchema;
use crate::harness::{validate_harness, StepHarnessRecord};
use crate::loss::StepLossCode;
use crate::writer::{push_ref, push_refs, string, Ref, StepEmit};

const META_PREFIX: &str = "cadmpeg.harness.v1:";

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

fn fmt_vec3(v: &[f64; 3]) -> String {
    format!("{},{},{}", v[0], v[1], v[2])
}

fn fmt_mat4(m: &[f64; 16]) -> String {
    m.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn fmt_polyline(pts: &[[f64; 3]]) -> String {
    pts.iter().map(fmt_vec3).collect::<Vec<_>>().join("|")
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
        out.push_str("'cadmpeg_harness',");
        out.push_str(&string(&text));
    })
}

/// Loads harness records from `native.step.harness`.
pub(crate) fn load_records(namespace: Option<&NativeNamespace>) -> Vec<StepHarnessRecord> {
    let Some(arena) = namespace.and_then(|ns| ns.arenas().get(crate::native::HARNESS_ARENA)) else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|value| {
                    cadmpeg_core::serde_erase::json::from_value::<StepHarnessRecord>(value).ok()
                })
        })
        .collect()
}

fn unrepresentable_items(record: &StepHarnessRecord) -> Vec<String> {
    let mut items = Vec::new();
    for occ in &record.connector_occurrences {
        items.push(format!("connector:{}", occ.occurrence_id));
    }
    for seg in &record.route_segments {
        items.push(format!("route:{}", seg.segment_id));
    }
    for wire in &record.wires {
        items.push(format!("wire:{}", wire.wire_id));
    }
    for grp in &record.groupings {
        items.push(format!("group:{}({})", grp.group_id, grp.kind.label()));
    }
    items
}

/// Evaluates export losses and target-schema gaps before writing.
///
/// On unsupported targets (`AP203`, `AP214`), emits `harness.schema-unavailable`
/// and `harness.mapping-unsupported` notes explicitly naming every affected wire
/// and route segment. When `refuse_lossy` is `true`, returns `Err` naming all
/// lossy items.
pub(crate) fn plan_losses(
    records: &[StepHarnessRecord],
    schema: StepSchema,
    refuse_lossy: bool,
) -> Result<Vec<LossNote>, CodecError> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let mut losses = Vec::new();
    let mut refusal_reasons = Vec::new();

    for record in records {
        if !schema.supports_harness() {
            let missing = unrepresentable_items(record);
            let msg = format!(
                "harness '{}' cannot be represented losslessly in {}; unrepresentable items: {}",
                record.scope,
                schema.id(),
                missing.join(", ")
            );
            losses.push(StepLossCode::HarnessSchemaUnavailable.note(msg.clone()));
            refusal_reasons.push(msg);

            for wire in &record.wires {
                let wire_msg = format!(
                    "wire '{}' ({}->{}, route {:?}) has no lossless AP242 harness mapping in {}",
                    wire.wire_id,
                    wire.from.display(),
                    wire.to.display(),
                    wire.route_segment_ids,
                    schema.id()
                );
                losses.push(StepLossCode::HarnessMappingUnsupported.note(wire_msg.clone()));
                refusal_reasons.push(wire_msg);
            }
            for seg in &record.route_segments {
                let seg_msg = format!(
                    "route segment '{}' ({}, {:.3} mm) has no lossless AP242 harness mapping in {}",
                    seg.segment_id,
                    seg.role.label(),
                    seg.computed_length_mm(),
                    schema.id()
                );
                losses.push(StepLossCode::HarnessMappingUnsupported.note(seg_msg));
            }
        }

        for diag in validate_harness(record) {
            let code = match diag.code.as_str() {
                "harness.unresolved-pin" => StepLossCode::HarnessUnresolvedPin,
                "harness.duplicate-pin-id" => StepLossCode::HarnessDuplicatePinId,
                "harness.route-cut-length-diverged" => StepLossCode::HarnessRouteCutLengthDiverged,
                "harness.segment-missing" => StepLossCode::HarnessSegmentMissing,
                "harness.grouping-unrepresentable" => StepLossCode::HarnessGroupingUnrepresentable,
                "harness.mapping-unsupported" => StepLossCode::HarnessMappingUnsupported,
                "harness.schema-unavailable" => StepLossCode::HarnessSchemaUnavailable,
                "harness.schema-mismatch" => StepLossCode::HarnessSchemaMismatch,
                _ => continue,
            };
            losses.push(code.note(diag.message.clone()));
            refusal_reasons.push(diag.message);
        }
    }

    if refuse_lossy && !refusal_reasons.is_empty() {
        return Err(CodecError::InvalidInput(format!(
            "refusing lossy export of electrical wire harness to {}: {}",
            schema.id(),
            refusal_reasons.join("; ")
        )));
    }
    Ok(losses)
}

/// Emits AP242 electrical wire harness records as fresh deterministic Part 21 entities.
pub(crate) fn emit_records(
    emitter: &mut impl StepEmit,
    records: &[StepHarnessRecord],
    schema: StepSchema,
) {
    if records.is_empty() || !schema.supports_harness() {
        return;
    }

    let mm_unit = emitter.emit_with("LENGTH_UNIT", |out| {
        out.push_str("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )");
    });
    let harness_ctx = emitter.emit_with("GEOMETRIC_REPRESENTATION_CONTEXT", |out| {
        out.push_str("( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((");
        push_ref(out, mm_unit);
        out.push_str(")) REPRESENTATION_CONTEXT('harness','3D') )");
    });

    for record in records {
        let mut rep_items: Vec<Ref> = Vec::new();
        let mut scope_fields = vec![("scope", record.scope.clone())];
        if let Some(ver) = record.xml_schema_version.as_deref() {
            scope_fields.push(("xml_ver", ver.to_owned()));
        }
        if let Some(ns) = record.xml_namespace.as_deref() {
            scope_fields.push(("xml_ns", ns.to_owned()));
        }
        rep_items.push(emit_meta(emitter, "scope", &scope_fields));

        for def in &record.connector_definitions {
            rep_items.push(emit_meta(
                emitter,
                "cdef",
                &[
                    ("id", def.definition_id.clone()),
                    ("name", def.name.clone()),
                ],
            ));
            for contact in &def.contacts {
                let mut fields = vec![
                    ("def", def.definition_id.clone()),
                    ("id", contact.local_id.clone()),
                    ("label", contact.label.clone()),
                    ("pos", fmt_vec3(&contact.local_position_mm)),
                ];
                if let Some(cav) = contact.cavity_index {
                    fields.push(("cavity", cav.to_string()));
                }
                rep_items.push(emit_meta(emitter, "cdef_pin", &fields));
            }
        }

        for occ in &record.connector_occurrences {
            let placement_ref = emit_axis2(emitter, &occ.occurrence_id, &occ.placement);
            rep_items.push(placement_ref);
            let fields = vec![
                ("id", occ.occurrence_id.clone()),
                ("def", occ.definition_id.clone()),
                ("path", occ.occurrence_path.clone()),
                ("label", occ.label.clone()),
                ("m", fmt_mat4(&occ.placement)),
            ];
            rep_items.push(emit_meta(emitter, "cocc", &fields));
            for contact in &occ.contacts {
                let mut pfields = vec![
                    ("occ", occ.occurrence_id.clone()),
                    ("id", contact.local_id.clone()),
                    ("label", contact.label.clone()),
                    ("pos", fmt_vec3(&contact.local_position_mm)),
                ];
                if let Some(def_pin) = contact.definition_contact_id.as_deref() {
                    pfields.push(("def_pin", def_pin.to_owned()));
                }
                rep_items.push(emit_meta(emitter, "cocc_pin", &pfields));
            }
        }

        for node in &record.route_nodes {
            let pt_ref = emitter.emit_entity("CARTESIAN_POINT", |out| {
                out.push_str(&string(&node.node_id));
                out.push_str(",(");
                push_triple(
                    out,
                    node.position_mm[0],
                    node.position_mm[1],
                    node.position_mm[2],
                );
                out.push(')');
            });
            rep_items.push(pt_ref);
            rep_items.push(emit_meta(
                emitter,
                "rnode",
                &[
                    ("id", node.node_id.clone()),
                    ("label", node.label.clone()),
                    ("kind", node.node_kind.label().to_owned()),
                    ("pos", fmt_vec3(&node.position_mm)),
                ],
            ));
        }

        for seg in &record.route_segments {
            if !seg.polyline_mm.is_empty() {
                let mut pt_refs = Vec::with_capacity(seg.polyline_mm.len());
                for pt in &seg.polyline_mm {
                    let pt_ref = emitter.emit_entity("CARTESIAN_POINT", |out| {
                        out.push_str("'route_pt',(");
                        push_triple(out, pt[0], pt[1], pt[2]);
                        out.push(')');
                    });
                    pt_refs.push(pt_ref);
                }
                let poly_ref = emitter.emit_entity("POLYLINE", |out| {
                    out.push_str(&string(&seg.segment_id));
                    out.push(',');
                    push_refs(out, &pt_refs);
                });
                rep_items.push(poly_ref);
            }
            let mut fields = vec![
                ("id", seg.segment_id.clone()),
                ("label", seg.label.clone()),
                ("role", seg.role.label().to_owned()),
                ("pts", fmt_polyline(&seg.polyline_mm)),
            ];
            if let Some(start) = seg.start_node_id.as_deref() {
                fields.push(("start", start.to_owned()));
            }
            if let Some(end) = seg.end_node_id.as_deref() {
                fields.push(("end", end.to_owned()));
            }
            rep_items.push(emit_meta(emitter, "rseg", &fields));
        }

        for wire in &record.wires {
            let mut fields = vec![
                ("id", wire.wire_id.clone()),
                ("label", wire.label.clone()),
                ("from_occ", wire.from.connector_occurrence_id.clone()),
                ("from_pin", wire.from.contact_local_id.clone()),
                ("to_occ", wire.to.connector_occurrence_id.clone()),
                ("to_pin", wire.to.contact_local_id.clone()),
                ("segs", wire.route_segment_ids.join(",")),
            ];
            if let Some(cut) = wire.supplied_cut_length_mm {
                fields.push(("cut", cut.to_string()));
            }
            if let Some(sig) = wire.signal_name.as_deref() {
                fields.push(("sig", sig.to_owned()));
            }
            if let Some(gauge) = wire.gauge_mm2 {
                fields.push(("gauge", gauge.to_string()));
            }
            if let Some(color) = wire.color.as_deref() {
                fields.push(("color", color.to_owned()));
            }
            rep_items.push(emit_meta(emitter, "wire", &fields));
        }

        for grp in &record.groupings {
            emitter.emit_entity("GROUP", |out| {
                out.push_str(&string(&grp.group_id));
                out.push(',');
                out.push_str(&string(grp.kind.label()));
            });
            rep_items.push(emit_meta(
                emitter,
                "group",
                &[
                    ("id", grp.group_id.clone()),
                    ("label", grp.label.clone()),
                    ("kind", grp.kind.label().to_owned()),
                    ("segs", grp.member_segment_ids.join(",")),
                    ("wires", grp.member_wire_ids.join(",")),
                    ("occs", grp.member_occurrence_ids.join(",")),
                ],
            ));
        }

        emitter.emit_entity("REPRESENTATION", |out| {
            out.push_str(&string(&format!("harness:{}", record.scope)));
            out.push(',');
            push_refs(out, &rep_items);
            out.push(',');
            push_ref(out, harness_ctx);
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_field_keeps_a_character_outside_ascii() {
        assert_eq!(super::escape_field("é;é"), "é%3Bé");
    }
}
