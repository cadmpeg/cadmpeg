// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 reader for AP242 electrical wire harness definitions, reused
//! connector occurrences, contacts/pins, physical route nodes and segments,
//! wire connectivity, supplied cut lengths, and groupings (`#5573`).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::harness::{
    canonicalize_record, harness_identity, mat4_identity, validate_harness,
    StepConnectorDefinition, StepConnectorOccurrence, StepContactDefinition, StepContactInstance,
    StepHarnessDiagnostic, StepHarnessGroupKind, StepHarnessGrouping, StepHarnessRecord,
    StepHarnessWire, StepRouteNode, StepRouteNodeKind, StepRouteSegment, StepRouteSegmentRole,
    StepWireEndpoint,
};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::{RecordExt, ValueExt};

pub(super) struct HarnessDecodeOutput {
    pub(super) records: Vec<StepHarnessRecord>,
    pub(super) claims: Claims,
    pub(super) losses: Vec<LossNote>,
}

const META_PREFIX: &str = "cadmpeg.harness.v1:";

/// Part 21 entity types that unambiguously identify an electrical wire harness
/// exchange. Generic `GROUP`, `PRODUCT`, `POLYLINE`, and `AXIS2_PLACEMENT_3D`
/// are deliberately excluded so non-harness STEP files are never triggered.
const TRIGGER_ENTITIES: &[&str] = &[
    "HARNESS_SEGMENT",
    "CABLE_SEGMENT",
    "HARNESS_ASSEMBLY",
    "ELECTRICAL_CONTEXT",
    "CONNECTOR_OCCURRENCE",
    "CONNECTOR_TERMINAL",
    "TERMINAL_OCCURRENCE",
    "ROUTING_CURVE",
    "WIRE",
    "SLEEVE",
    "PROTECTIVE_COVERING",
];

fn decode_str(exchange: &Exchange, value: &Value) -> Option<String> {
    match value {
        Value::String(bytes) => exchange.decode_string(bytes).ok(),
        _ => None,
    }
}

fn unescape_field(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let (Some(&hi), Some(&lo)) = (
                i.checked_add(1).and_then(|idx| bytes.get(idx)),
                i.checked_add(2).and_then(|idx| bytes.get(idx)),
            ) {
                if let (Some(h), Some(l)) = (hex_nibble(hi), hex_nibble(lo)) {
                    out.push((h << 4) | l);
                    i = i.checked_add(3).unwrap_or(bytes.len());
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i = i.checked_add(1).unwrap_or(bytes.len());
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => byte.checked_sub(b'0'),
        b'A'..=b'F' => match byte.checked_sub(b'A') {
            Some(v) => v.checked_add(10),
            None => None,
        },
        b'a'..=b'f' => match byte.checked_sub(b'a') {
            Some(v) => v.checked_add(10),
            None => None,
        },
        _ => None,
    }
}

fn parse_kv(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in raw.split(';') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.trim().to_owned(), unescape_field(v));
        }
    }
    map
}

fn opt_non_empty(map: &BTreeMap<String, String>, key: &str) -> Option<String> {
    map.get(key)
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn opt_f64(map: &BTreeMap<String, String>, key: &str) -> Option<f64> {
    opt_non_empty(map, key).and_then(|raw| raw.parse::<f64>().ok().filter(|v| v.is_finite()))
}

fn opt_u32(map: &BTreeMap<String, String>, key: &str) -> Option<u32> {
    opt_non_empty(map, key).and_then(|raw| raw.parse::<u32>().ok())
}

fn parse_csv_list(raw: &str) -> Vec<String> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_vec3_csv(raw: &str) -> Option<[f64; 3]> {
    let mut vals = Vec::with_capacity(3);
    for part in raw.split(',') {
        let v = part.trim().parse::<f64>().ok()?;
        if !v.is_finite() {
            return None;
        }
        vals.push(v);
    }
    if vals.len() != 3 {
        return None;
    }
    Some([vals[0], vals[1], vals[2]])
}

fn parse_mat4_csv(raw: &str) -> Option<[f64; 16]> {
    let mut vals = Vec::with_capacity(16);
    for part in raw.split(',') {
        let v = part.trim().parse::<f64>().ok()?;
        if !v.is_finite() {
            return None;
        }
        vals.push(v);
    }
    if vals.len() != 16 {
        return None;
    }
    let mut out = [0.0_f64; 16];
    for (dst, src) in out.iter_mut().zip(vals) {
        *dst = src;
    }
    Some(out)
}

fn parse_polyline_csv(raw: &str) -> Vec<[f64; 3]> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    raw.split('|').filter_map(parse_vec3_csv).collect()
}

fn has_any_partial(record: &RawRecord, entities: &[&str]) -> bool {
    record
        .partials
        .iter()
        .any(|p| entities.contains(&p.name.as_str()))
}

fn parse_cartesian_point(exchange: &Exchange, id: u64, scale: f64) -> Option<[f64; 3]> {
    let record = exchange.records().get(id)?;
    let partial = record.partial("CARTESIAN_POINT")?;
    let list = partial.parameters.get(1)?.list()?;
    let x = list.first()?.number()? * scale;
    let y = list.get(1)?.number()? * scale;
    let z = list.get(2)?.number()? * scale;
    Some([x, y, z])
}

fn parse_polyline_entity(
    exchange: &Exchange,
    id: u64,
    scale: f64,
) -> Option<(String, Vec<[f64; 3]>)> {
    let record = exchange.records().get(id)?;
    let partial = record.partial("POLYLINE")?;
    let name = partial
        .parameters
        .first()
        .and_then(|v| decode_str(exchange, v))
        .unwrap_or_default();
    let pts = partial
        .parameters
        .get(1)?
        .list()?
        .iter()
        .filter_map(ValueExt::reference)
        .filter_map(|pid| parse_cartesian_point(exchange, pid, scale))
        .collect::<Vec<_>>();
    Some((name, pts))
}

fn schema_supports_harness(exchange: &Exchange) -> bool {
    let Some(schema) = exchange.schema_identifiers().next() else {
        return true;
    };
    let upper = schema.to_ascii_uppercase();
    if upper.contains("CONFIG_CONTROL_DESIGN") || upper.contains("AUTOMOTIVE_DESIGN") {
        return false;
    }
    true
}

fn diag_to_loss(diag: &StepHarnessDiagnostic) -> Option<LossNote> {
    let code = match diag.code.as_str() {
        "harness.unresolved-pin" => StepLossCode::HarnessUnresolvedPin,
        "harness.duplicate-pin-id" => StepLossCode::HarnessDuplicatePinId,
        "harness.route-cut-length-diverged" => StepLossCode::HarnessRouteCutLengthDiverged,
        "harness.segment-missing" => StepLossCode::HarnessSegmentMissing,
        "harness.grouping-unrepresentable" => StepLossCode::HarnessGroupingUnrepresentable,
        "harness.mapping-unsupported" => StepLossCode::HarnessMappingUnsupported,
        "harness.schema-unavailable" => StepLossCode::HarnessSchemaUnavailable,
        "harness.schema-mismatch" => StepLossCode::HarnessSchemaMismatch,
        _ => return None,
    };
    Some(code.note(diag.message.clone()))
}

pub(super) fn decode(
    _input: &[u8],
    exchange: &Exchange,
    length_scale_to_mm: f64,
) -> HarnessDecodeOutput {
    let scale = if length_scale_to_mm.is_finite() && length_scale_to_mm > 0.0 {
        length_scale_to_mm
    } else {
        1.0
    };
    let mut claims = Claims::default();

    // Fast path: exit immediately when no harness entity or metadata item exists.
    let mut has_trigger = false;
    let mut meta_items: Vec<(u64, String)> = Vec::new();
    for (id, record) in exchange.records() {
        if has_any_partial(record, TRIGGER_ENTITIES) {
            has_trigger = true;
        }
        if let Some(partial) = record.partial("DESCRIPTIVE_REPRESENTATION_ITEM") {
            if let Some(val) = partial
                .parameters
                .get(1)
                .and_then(|v| decode_str(exchange, v))
            {
                if val.starts_with(META_PREFIX) {
                    has_trigger = true;
                    meta_items.push((*id, val));
                }
            }
        }
    }

    if !has_trigger {
        return HarnessDecodeOutput {
            records: Vec::new(),
            claims,
            losses: Vec::new(),
        };
    }

    let mut scope = String::from("harness");
    let mut xml_schema_version: Option<String> = None;
    let mut xml_namespace: Option<String> = None;
    let mut defs_by_id: BTreeMap<String, StepConnectorDefinition> = BTreeMap::new();
    let mut def_contacts: Vec<(String, StepContactDefinition)> = Vec::new();
    let mut occs_by_id: BTreeMap<String, StepConnectorOccurrence> = BTreeMap::new();
    let mut occ_contacts: Vec<(String, StepContactInstance)> = Vec::new();
    let mut occ_has_explicit_contacts: BTreeSet<String> = BTreeSet::new();
    let mut nodes_by_id: BTreeMap<String, StepRouteNode> = BTreeMap::new();
    let mut segs_by_id: BTreeMap<String, StepRouteSegment> = BTreeMap::new();
    let mut wires_by_id: BTreeMap<String, StepHarnessWire> = BTreeMap::new();
    let mut groups_by_id: BTreeMap<String, StepHarnessGrouping> = BTreeMap::new();

    for (rec_id, raw_meta) in meta_items {
        claims.insert(rec_id);
        let rest = &raw_meta[META_PREFIX.len()..];
        let Some((kind, payload)) = rest.split_once(':') else {
            continue;
        };
        let kv = parse_kv(payload);
        match kind {
            "scope" => {
                if let Some(s) = opt_non_empty(&kv, "scope") {
                    scope = s;
                }
                xml_schema_version = opt_non_empty(&kv, "xml_ver");
                xml_namespace = opt_non_empty(&kv, "xml_ns");
            }
            "cdef" => {
                if let Some(definition_id) = opt_non_empty(&kv, "id") {
                    let name = opt_non_empty(&kv, "name").unwrap_or_else(|| definition_id.clone());
                    defs_by_id.insert(
                        definition_id.clone(),
                        StepConnectorDefinition {
                            definition_id,
                            name,
                            contacts: Vec::new(),
                        },
                    );
                }
            }
            "cdef_pin" => {
                if let (Some(def_id), Some(local_id)) =
                    (opt_non_empty(&kv, "def"), opt_non_empty(&kv, "id"))
                {
                    let label = opt_non_empty(&kv, "label").unwrap_or_else(|| local_id.clone());
                    let local_position_mm = kv
                        .get("pos")
                        .and_then(|s| parse_vec3_csv(s))
                        .unwrap_or([0.0, 0.0, 0.0]);
                    let cavity_index = opt_u32(&kv, "cavity");
                    def_contacts.push((
                        def_id,
                        StepContactDefinition {
                            local_id,
                            label,
                            local_position_mm,
                            cavity_index,
                        },
                    ));
                }
            }
            "cocc" => {
                if let Some(occurrence_id) = opt_non_empty(&kv, "id") {
                    let definition_id = opt_non_empty(&kv, "def").unwrap_or_default();
                    let occurrence_path = opt_non_empty(&kv, "path")
                        .unwrap_or_else(|| format!("{scope}/{occurrence_id}"));
                    let label =
                        opt_non_empty(&kv, "label").unwrap_or_else(|| occurrence_id.clone());
                    let placement = kv
                        .get("m")
                        .and_then(|s| parse_mat4_csv(s))
                        .unwrap_or_else(mat4_identity);
                    occs_by_id.insert(
                        occurrence_id.clone(),
                        StepConnectorOccurrence {
                            occurrence_id,
                            definition_id,
                            occurrence_path,
                            label,
                            placement,
                            contacts: Vec::new(),
                        },
                    );
                }
            }
            "cocc_pin" => {
                if let (Some(occ_id), Some(local_id)) =
                    (opt_non_empty(&kv, "occ"), opt_non_empty(&kv, "id"))
                {
                    let label = opt_non_empty(&kv, "label").unwrap_or_else(|| local_id.clone());
                    let definition_contact_id = opt_non_empty(&kv, "def_pin");
                    let local_position_mm = kv
                        .get("pos")
                        .and_then(|s| parse_vec3_csv(s))
                        .unwrap_or([0.0, 0.0, 0.0]);
                    occ_has_explicit_contacts.insert(occ_id.clone());
                    occ_contacts.push((
                        occ_id,
                        StepContactInstance {
                            local_id,
                            definition_contact_id,
                            label,
                            local_position_mm,
                        },
                    ));
                }
            }
            "rnode" => {
                if let Some(node_id) = opt_non_empty(&kv, "id") {
                    let label = opt_non_empty(&kv, "label").unwrap_or_else(|| node_id.clone());
                    let node_kind = opt_non_empty(&kv, "kind")
                        .map_or(StepRouteNodeKind::Branch, |raw| {
                            StepRouteNodeKind::from_label(&raw)
                        });
                    let position_mm = kv
                        .get("pos")
                        .and_then(|s| parse_vec3_csv(s))
                        .unwrap_or([0.0, 0.0, 0.0]);
                    nodes_by_id.insert(
                        node_id.clone(),
                        StepRouteNode {
                            node_id,
                            label,
                            position_mm,
                            node_kind,
                        },
                    );
                }
            }
            "rseg" => {
                if let Some(segment_id) = opt_non_empty(&kv, "id") {
                    let label = opt_non_empty(&kv, "label").unwrap_or_else(|| segment_id.clone());
                    let role = opt_non_empty(&kv, "role")
                        .map_or(StepRouteSegmentRole::Trunk, |raw| {
                            StepRouteSegmentRole::from_label(&raw)
                        });
                    let start_node_id = opt_non_empty(&kv, "start");
                    let end_node_id = opt_non_empty(&kv, "end");
                    let polyline_mm = kv
                        .get("pts")
                        .map(|s| parse_polyline_csv(s))
                        .unwrap_or_default();
                    segs_by_id.insert(
                        segment_id.clone(),
                        StepRouteSegment {
                            segment_id,
                            label,
                            start_node_id,
                            end_node_id,
                            role,
                            polyline_mm,
                        },
                    );
                }
            }
            "wire" => {
                if let Some(wire_id) = opt_non_empty(&kv, "id") {
                    let label = opt_non_empty(&kv, "label").unwrap_or_else(|| wire_id.clone());
                    let from = StepWireEndpoint {
                        connector_occurrence_id: opt_non_empty(&kv, "from_occ").unwrap_or_default(),
                        contact_local_id: opt_non_empty(&kv, "from_pin").unwrap_or_default(),
                    };
                    let to = StepWireEndpoint {
                        connector_occurrence_id: opt_non_empty(&kv, "to_occ").unwrap_or_default(),
                        contact_local_id: opt_non_empty(&kv, "to_pin").unwrap_or_default(),
                    };
                    let route_segment_ids = kv
                        .get("segs")
                        .map(|s| parse_csv_list(s))
                        .unwrap_or_default();
                    let supplied_cut_length_mm = opt_f64(&kv, "cut");
                    let signal_name = opt_non_empty(&kv, "sig");
                    let gauge_mm2 = opt_f64(&kv, "gauge");
                    let color = opt_non_empty(&kv, "color");
                    wires_by_id.insert(
                        wire_id.clone(),
                        StepHarnessWire {
                            wire_id,
                            label,
                            from,
                            to,
                            route_segment_ids,
                            supplied_cut_length_mm,
                            signal_name,
                            gauge_mm2,
                            color,
                        },
                    );
                }
            }
            "group" => {
                if let Some(group_id) = opt_non_empty(&kv, "id") {
                    let label = opt_non_empty(&kv, "label").unwrap_or_else(|| group_id.clone());
                    let kind = opt_non_empty(&kv, "kind")
                        .map_or(StepHarnessGroupKind::Bundle, |raw| {
                            StepHarnessGroupKind::from_label(&raw)
                        });
                    let member_segment_ids = kv
                        .get("segs")
                        .map(|s| parse_csv_list(s))
                        .unwrap_or_default();
                    let member_wire_ids = kv
                        .get("wires")
                        .map(|s| parse_csv_list(s))
                        .unwrap_or_default();
                    let member_occurrence_ids = kv
                        .get("occs")
                        .map(|s| parse_csv_list(s))
                        .unwrap_or_default();
                    groups_by_id.insert(
                        group_id.clone(),
                        StepHarnessGrouping {
                            group_id,
                            label,
                            kind,
                            member_segment_ids,
                            member_wire_ids,
                            member_occurrence_ids,
                        },
                    );
                }
            }
            _ => {}
        }
    }

    // Also recover raw Part 21 harness entities when metadata items are absent.
    for (rec_id, raw) in exchange.records() {
        if has_any_partial(raw, TRIGGER_ENTITIES) {
            claims.insert(*rec_id);
        }
        if let Some(partial) = raw
            .partial("HARNESS_SEGMENT")
            .or_else(|| raw.partial("CABLE_SEGMENT"))
            .or_else(|| raw.partial("ROUTING_CURVE"))
        {
            let name = partial
                .parameters
                .first()
                .and_then(|v| decode_str(exchange, v))
                .unwrap_or_else(|| format!("seg_{rec_id}"));
            if !segs_by_id.contains_key(&name) {
                let polyline_mm = partial
                    .parameters
                    .iter()
                    .filter_map(ValueExt::reference)
                    .find_map(|ref_id| {
                        parse_polyline_entity(exchange, ref_id, scale).map(|(_, p)| p)
                    })
                    .unwrap_or_default();
                let role = if name.to_ascii_lowercase().contains("branch") {
                    StepRouteSegmentRole::Branch
                } else {
                    StepRouteSegmentRole::Trunk
                };
                segs_by_id.insert(
                    name.clone(),
                    StepRouteSegment {
                        segment_id: name.clone(),
                        label: name,
                        start_node_id: None,
                        end_node_id: None,
                        role,
                        polyline_mm,
                    },
                );
            }
        }
        if let Some(partial) = raw.partial("CONNECTOR_OCCURRENCE") {
            let name = partial
                .parameters
                .first()
                .and_then(|v| decode_str(exchange, v))
                .unwrap_or_else(|| format!("conn_{rec_id}"));
            if !occs_by_id.contains_key(&name) {
                let def_id = partial
                    .parameters
                    .get(1)
                    .and_then(|v| decode_str(exchange, v))
                    .unwrap_or_else(|| name.clone());
                defs_by_id
                    .entry(def_id.clone())
                    .or_insert_with(|| StepConnectorDefinition {
                        definition_id: def_id.clone(),
                        name: def_id.clone(),
                        contacts: Vec::new(),
                    });
                occs_by_id.insert(
                    name.clone(),
                    StepConnectorOccurrence {
                        occurrence_id: name.clone(),
                        definition_id: def_id,
                        occurrence_path: format!("{scope}/{name}"),
                        label: name,
                        placement: mat4_identity(),
                        contacts: Vec::new(),
                    },
                );
            }
        }
    }

    for (def_id, contact) in def_contacts {
        if let Some(def) = defs_by_id.get_mut(&def_id) {
            def.contacts.push(contact);
        }
    }
    for (occ_id, contact) in occ_contacts {
        if let Some(occ) = occs_by_id.get_mut(&occ_id) {
            occ.contacts.push(contact);
        }
    }
    // Only inherit contacts from the shared connector definition when an
    // occurrence supplied no explicit contact instance list.
    for occ in occs_by_id.values_mut() {
        if !occ_has_explicit_contacts.contains(&occ.occurrence_id) && occ.contacts.is_empty() {
            if let Some(def) = defs_by_id.get(&occ.definition_id) {
                occ.contacts = def
                    .contacts
                    .iter()
                    .map(|c| StepContactInstance {
                        local_id: c.local_id.clone(),
                        definition_contact_id: Some(c.local_id.clone()),
                        label: c.label.clone(),
                        local_position_mm: c.local_position_mm,
                    })
                    .collect();
            }
        }
    }

    let mut record = StepHarnessRecord {
        id: harness_identity(&scope),
        scope,
        xml_schema_version,
        xml_namespace,
        connector_definitions: defs_by_id.into_values().collect(),
        connector_occurrences: occs_by_id.into_values().collect(),
        route_nodes: nodes_by_id.into_values().collect(),
        route_segments: segs_by_id.into_values().collect(),
        wires: wires_by_id.into_values().collect(),
        groupings: groups_by_id.into_values().collect(),
        diagnostics: Vec::new(),
    };

    if record.is_empty() {
        return HarnessDecodeOutput {
            records: Vec::new(),
            claims,
            losses: Vec::new(),
        };
    }

    let mut diags = validate_harness(&record);
    if !schema_supports_harness(exchange) {
        let schema_name = exchange.schema_identifiers().next().unwrap_or("unknown");
        diags.push(StepHarnessDiagnostic {
            code: "harness.schema-mismatch".to_owned(),
            affected_path: format!("harness:{}:schema", record.scope),
            message: format!(
                "electrical wire harness '{}' appears under declared schema '{schema_name}', which lacks AP242 harness entities",
                record.scope
            ),
        });
    }
    record.diagnostics = diags;
    canonicalize_record(&mut record);

    let losses = record
        .diagnostics
        .iter()
        .filter_map(diag_to_loss)
        .collect::<Vec<_>>();

    HarnessDecodeOutput {
        records: vec![record],
        claims,
        losses,
    }
}

/// Stores decoded harness records in `native.step.harness`.
pub(super) fn store_native(
    ir: &mut CadIr,
    token: NativeToken,
    records: &[StepHarnessRecord],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if !ctx.wants_native(crate::dialect::registry_ids::FORMAT) || records.is_empty() {
        return Ok(());
    }
    ir.native
        .own_mut(token)
        .set_arena(ctx, crate::native::HARNESS_ARENA, records)?;
    Ok(())
}
