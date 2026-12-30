// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 reader for AP242 composite laminate stacks, drop-off zones,
//! validation properties, and AP242 Edition 4 point/line/area composite
//! instructions (`#5564`).
//!
//! Runs after `exchange.restore(withheld_records)` so it can extract structured
//! laminate data into `native.step.laminate` without disturbing
//! `reader::composites` assembly withholding or opaque record retention.
//! Only claims `cadmpeg.laminate.v1:` metadata items and E4 composite
//! instruction entities.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::laminate::{
    canonicalize_record, laminate_identity, mat4_identity, validate_laminate, StepLaminateCore,
    StepLaminateDiagnostic, StepLaminateInstruction, StepLaminateInstructionGeometry,
    StepLaminateInstructionKind, StepLaminateInstructionScope, StepLaminateLocalFrame,
    StepLaminateOccurrence, StepLaminatePly, StepLaminatePlyPiece, StepLaminateRecord,
    StepLaminateSequence, StepLaminateValidationProperties, StepLaminateZone,
};
use crate::loss::StepLossCode;
use crate::parse::schema_identifier::split_schema_identifier;
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::product::{
    LAMINATE_TABLE_TYPES, PRODUCT_DEFINITION_FORMATION_TYPES, PRODUCT_DEFINITION_TYPES,
};
use super::{RecordExt, ValueExt};

pub(super) struct LaminateDecodeOutput {
    pub(super) records: Vec<StepLaminateRecord>,
    pub(super) claims: Claims,
    pub(super) losses: Vec<LossNote>,
}

const META_PREFIX: &str = "cadmpeg.laminate.v1:";

const ZONE_TYPES: &[&str] = &[
    "ZONE_STRUCTURAL_MAKEUP",
    "THICKNESS_LAMINATE_TABLE",
    "PERCENTAGE_LAMINATE_TABLE",
    "SMEARED_MATERIAL_DEFINITION",
];

const SEQUENCE_TYPES: &[&str] = &[
    "PLY_LAMINATE_SEQUENCE_DEFINITION",
    "COMPOSITE_ASSEMBLY_SEQUENCE_DEFINITION",
];

const E4_INSTRUCTION_ENTITIES: &[&str] = &[
    "POINT_ZONE_GIVEN_BY_POINT",
    "GUIDE_CURVE",
    "FIBRE_ORIENTATION_TOLERANCE_REGION",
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
        if bytes.get(i) == Some(&b'%') {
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
        if let Some(&b) = bytes.get(i) {
            out.push(b);
        }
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

fn opt_usize(map: &BTreeMap<String, String>, key: &str) -> Option<usize> {
    opt_non_empty(map, key).and_then(|raw| raw.parse::<usize>().ok())
}

fn parse_vec3_colon(raw: &str) -> Option<[f64; 3]> {
    let mut vals = Vec::with_capacity(3);
    for part in raw.split(':') {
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

fn parse_mat4_colon(raw: &str) -> Option<[f64; 16]> {
    let mut vals = Vec::with_capacity(16);
    for part in raw.split(':') {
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

fn parse_list_pipe(raw: &str) -> Vec<String> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    raw.split('|')
        .map(unescape_field)
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_params_pipe(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for entry in raw.split('|') {
        if let Some((k, v)) = entry.split_once(':') {
            let key = unescape_field(k);
            if !key.is_empty() {
                map.insert(key, unescape_field(v));
            }
        }
    }
    map
}

fn has_any_partial(record: &RawRecord, entities: &[&str]) -> bool {
    record
        .partials
        .iter()
        .any(|p| entities.contains(&p.name.as_str()))
}

fn parse_oid_arcs(raw_arcs: &str) -> Option<Vec<u64>> {
    let mut arcs = Vec::new();
    for token in raw_arcs.split_whitespace() {
        arcs.push(token.parse::<u64>().ok()?);
    }
    if arcs.is_empty() {
        None
    } else {
        Some(arcs)
    }
}

/// Checks whether the declared `FILE_SCHEMA` is AP242 Edition 4
/// (ISO/TS 10303-442 ed-7, `{ 1 0 10303 442 7 1 4 }`).
pub(crate) fn schema_supports_e4_instructions(exchange: &Exchange) -> bool {
    let Some(schema) = exchange.schema_identifiers().next() else {
        return false;
    };
    let Some((name, arcs_opt)) = split_schema_identifier(schema) else {
        return false;
    };
    if !name
        .to_ascii_uppercase()
        .contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF")
    {
        return false;
    }
    let Some(raw_arcs) = arcs_opt else {
        return false;
    };
    parse_oid_arcs(raw_arcs).is_some_and(|arcs| arcs == [1, 0, 10303, 442, 7, 1, 4])
}

fn diag_to_loss(diag: &StepLaminateDiagnostic) -> Option<LossNote> {
    let code = match diag.code.as_str() {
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
    Some(code.note(diag.message.clone()))
}

fn cartesian_point_coords(exchange: &Exchange, id: u64) -> Option<[f64; 3]> {
    let record = exchange.records().get(id)?;
    let partial = record.partial("CARTESIAN_POINT")?;
    let list = partial.parameters.get(1)?.list()?;
    let mut vals = Vec::with_capacity(3);
    for v in list {
        vals.push(v.number()?);
    }
    let x = vals.first().copied()?;
    let y = vals.get(1).copied().unwrap_or(0.0);
    let z = vals.get(2).copied().unwrap_or(0.0);
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn e4_kind_for_entity(name: &str) -> Option<StepLaminateInstructionKind> {
    match name {
        "POINT_ZONE_GIVEN_BY_POINT" => Some(StepLaminateInstructionKind::Point),
        "GUIDE_CURVE" => Some(StepLaminateInstructionKind::Line),
        "FIBRE_ORIENTATION_TOLERANCE_REGION" => Some(StepLaminateInstructionKind::Area),
        _ => None,
    }
}

fn product_name_for_def(
    exchange: &Exchange,
    def_id: u64,
    formations: &BTreeMap<u64, u64>,
) -> Option<String> {
    let def = exchange.records().get(def_id)?;
    let form_id = def
        .partial("PRODUCT_DEFINITION")
        .map_or(def.parameters(), |p| &p.parameters)
        .get(2)?
        .reference()?;
    let prod_id = formations.get(&form_id).copied()?;
    let prod = exchange.records().get(prod_id)?;
    prod.partial("PRODUCT")
        .map_or(prod.parameters(), |p| &p.parameters)
        .first()
        .and_then(|v| decode_str(exchange, v))
}

fn decode_native_part21_layup(exchange: &Exchange) -> Option<StepLaminateRecord> {
    let mut tables: Vec<u64> = Vec::new();
    let mut sequences: BTreeSet<u64> = BTreeSet::new();
    let mut zones: Vec<u64> = Vec::new();
    for (&id, record) in exchange.records() {
        if has_any_partial(record, &LAMINATE_TABLE_TYPES) {
            tables.push(id);
        } else if has_any_partial(record, SEQUENCE_TYPES) {
            sequences.insert(id);
        } else if has_any_partial(record, ZONE_TYPES) {
            zones.push(id);
        }
    }
    if tables.is_empty() && sequences.is_empty() && zones.is_empty() {
        return None;
    }

    let formations: BTreeMap<u64, u64> = exchange
        .entities_any(PRODUCT_DEFINITION_FORMATION_TYPES)
        .filter_map(|(id, record)| {
            let prod_ref = record
                .partial("PRODUCT_DEFINITION_FORMATION")
                .map_or(record.parameters(), |p| &p.parameters)
                .get(2)?
                .reference()?;
            Some((id, prod_ref))
        })
        .collect();

    let mut ply_products: BTreeSet<u64> = BTreeSet::new();
    let mut core_products: BTreeSet<u64> = BTreeSet::new();
    for (_, record) in exchange.entities("PRODUCT_RELATED_PRODUCT_CATEGORY") {
        let cat = record
            .partial("PRODUCT_CATEGORY")
            .map_or(record.parameters(), |p| &p.parameters)
            .first()
            .and_then(|v| decode_str(exchange, v))
            .map(|s| s.trim().to_ascii_lowercase().replace(' ', "_"));
        let target = match cat.as_deref() {
            Some("ply") => &mut ply_products,
            Some("processed_core") => &mut core_products,
            _ => continue,
        };
        target.extend(
            record
                .partial("PRODUCT_RELATED_PRODUCT_CATEGORY")
                .and_then(|p| p.parameters.iter().find_map(ValueExt::list))
                .into_iter()
                .flatten()
                .filter_map(ValueExt::reference),
        );
    }

    let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (_, record) in exchange.entities("NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
        let params = record
            .partial("PRODUCT_DEFINITION_RELATIONSHIP")
            .or_else(|| record.partial("NEXT_ASSEMBLY_USAGE_OCCURRENCE"))
            .map_or(record.parameters(), |p| &p.parameters);
        if let (Some(parent), Some(child)) = (
            params.get(3).and_then(ValueExt::reference),
            params.get(4).and_then(ValueExt::reference),
        ) {
            children.entry(parent).or_default().push(child);
        }
    }

    let mut def_to_product: BTreeMap<u64, u64> = BTreeMap::new();
    for id in exchange.matching_entity_ids(|name| {
        PRODUCT_DEFINITION_TYPES.contains(&name)
            || LAMINATE_TABLE_TYPES.contains(&name)
            || SEQUENCE_TYPES.contains(&name)
            || ZONE_TYPES.contains(&name)
    }) {
        if let Some(rec) = exchange.records().get(id) {
            if let Some(form_id) = rec
                .partial("PRODUCT_DEFINITION")
                .map_or(rec.parameters(), |p| &p.parameters)
                .get(2)
                .and_then(ValueExt::reference)
            {
                if let Some(&prod_id) = formations.get(&form_id) {
                    def_to_product.insert(id, prod_id);
                }
            }
        }
    }

    tables.sort_unstable();
    let table_id = tables.first().copied().or_else(|| zones.first().copied());
    let panel_name = table_id
        .and_then(|tid| product_name_for_def(exchange, tid, &formations))
        .unwrap_or_else(|| "laminate_panel".to_owned());
    let panel_id = panel_name.clone();

    // Follow explicit NAUO sequence chain starting from the laminate table so
    // sequence order is invariant to Part 21 entity `#id` numbering.
    let mut ordered_seqs: Vec<u64> = Vec::new();
    let mut visited_seqs: BTreeSet<u64> = BTreeSet::new();
    if let Some(root) = table_id {
        let mut cursor = children
            .get(&root)
            .into_iter()
            .flatten()
            .copied()
            .find(|c| sequences.contains(c));
        while let Some(seq_id) = cursor {
            if !visited_seqs.insert(seq_id) {
                break;
            }
            ordered_seqs.push(seq_id);
            cursor = children
                .get(&seq_id)
                .into_iter()
                .flatten()
                .copied()
                .find(|c| sequences.contains(c) && !visited_seqs.contains(c));
        }
    }
    // Append any unchained sequences sorted by logical name (never `#id`).
    let mut remaining: Vec<(String, u64)> = sequences
        .iter()
        .copied()
        .filter(|id| !visited_seqs.contains(id))
        .map(|id| {
            let label = exchange
                .records()
                .get(id)
                .map(|r| r.partials.first())
                .and_then(|p| p.parameters.first())
                .and_then(|v| decode_str(exchange, v))
                .unwrap_or_default();
            (label, id)
        })
        .collect();
    remaining.sort_by(|a, b| a.0.cmp(&b.0));
    ordered_seqs.extend(remaining.into_iter().map(|(_, id)| id));

    let mut out_sequences = Vec::new();
    let mut out_plies = Vec::new();
    let mut out_cores = Vec::new();
    let mut seen_plies: BTreeSet<String> = BTreeSet::new();
    let mut seen_cores: BTreeSet<String> = BTreeSet::new();

    for (idx, seq_id) in ordered_seqs.iter().enumerate() {
        let seq_name = exchange
            .records()
            .get(*seq_id)
            .map(|r| r.partials.first())
            .and_then(|p| p.parameters.first())
            .and_then(|v| decode_str(exchange, v))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("SEQ_{idx}"));
        let mut constituent_ids = Vec::new();
        for child_id in children.get(seq_id).into_iter().flatten().copied() {
            if sequences.contains(&child_id) {
                continue;
            }
            let Some(&prod_id) = def_to_product.get(&child_id) else {
                continue;
            };
            let cname = product_name_for_def(exchange, child_id, &formations)
                .unwrap_or_else(|| format!("constituent_{child_id}"));
            if ply_products.contains(&prod_id) {
                constituent_ids.push(cname.clone());
                if seen_plies.insert(cname.clone()) {
                    out_plies.push(StepLaminatePly {
                        ply_id: cname.clone(),
                        name: cname,
                        orientation_deg: 0.0,
                        thickness_mm: 0.0,
                        material_ref: None,
                        orientation_frame_id: None,
                        stock_ref: None,
                        boundary_ref: None,
                        support_surface_ref: None,
                        applied_area_mm2: None,
                        material_usage_kg: None,
                    });
                }
            } else if core_products.contains(&prod_id) {
                constituent_ids.push(cname.clone());
                if seen_cores.insert(cname.clone()) {
                    out_cores.push(StepLaminateCore {
                        core_id: cname.clone(),
                        name: cname,
                        thickness_mm: 0.0,
                        material_ref: None,
                        density_kg_m3: None,
                        cell_size_mm: None,
                        applied_area_mm2: None,
                        material_usage_kg: None,
                    });
                }
            }
        }
        out_sequences.push(StepLaminateSequence {
            sequence_id: seq_name,
            order_index: idx,
            constituent_ids,
        });
    }

    let mut out_zones = Vec::new();
    for zid in zones {
        let zname = exchange
            .records()
            .get(zid)
            .map(|r| r.partials.first())
            .and_then(|p| p.parameters.first())
            .and_then(|v| decode_str(exchange, v))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "ZONE".to_owned());
        out_zones.push(StepLaminateZone {
            zone_id: zname.clone(),
            name: zname,
            active_ply_ids: Vec::new(),
            dropped_ply_ids: Vec::new(),
            stack_direction: [0.0, 0.0, 1.0],
            boundary_ref: None,
            material_ref: None,
            support_surface_ref: None,
            nominal_thickness_mm: None,
        });
    }

    let mut rec = StepLaminateRecord {
        id: laminate_identity(&panel_id),
        scope: panel_id.clone(),
        panel_id,
        panel_name,
        source_revision: None,
        local_frame: None,
        sequences: out_sequences,
        plies: out_plies,
        cores: out_cores,
        ply_pieces: Vec::new(),
        zones: out_zones,
        occurrences: Vec::new(),
        instructions: Vec::new(),
        validation_properties: None,
        diagnostics: Vec::new(),
    };
    canonicalize_record(&mut rec);
    Some(rec)
}

pub(super) fn decode(
    _input: &[u8],
    exchange: &Exchange,
    length_scale_to_mm: f64,
) -> LaminateDecodeOutput {
    let mut claims = Claims::default();
    let mut meta_items: Vec<(u64, String)> = Vec::new();
    let mut e4_entities: Vec<(u64, &RawRecord)> = Vec::new();

    for (id, record) in exchange.records() {
        if has_any_partial(record, E4_INSTRUCTION_ENTITIES) {
            e4_entities.push((*id, record));
        }
        if let Some(partial) = record.partial("DESCRIPTIVE_REPRESENTATION_ITEM") {
            if let Some(val) = partial
                .parameters
                .get(1)
                .and_then(|v| decode_str(exchange, v))
            {
                if val.starts_with(META_PREFIX) {
                    meta_items.push((*id, val));
                }
            }
        }
    }

    let has_native_layup = exchange.has_entity_matching(|name| {
        LAMINATE_TABLE_TYPES.contains(&name)
            || SEQUENCE_TYPES.contains(&name)
            || ZONE_TYPES.contains(&name)
    });

    if meta_items.is_empty() && e4_entities.is_empty() && !has_native_layup {
        return LaminateDecodeOutput {
            records: Vec::new(),
            claims,
            losses: Vec::new(),
        };
    }

    let mut scope = String::from("laminate");
    let mut panel_id = String::from("PANEL");
    let mut panel_name = String::from("PANEL");
    let mut source_revision: Option<String> = None;
    let mut local_frame: Option<StepLaminateLocalFrame> = None;
    let mut sequences: Vec<StepLaminateSequence> = Vec::new();
    let mut plies: Vec<StepLaminatePly> = Vec::new();
    let mut cores: Vec<StepLaminateCore> = Vec::new();
    let mut ply_pieces: Vec<StepLaminatePlyPiece> = Vec::new();
    let mut zones: Vec<StepLaminateZone> = Vec::new();
    let mut occurrences: Vec<StepLaminateOccurrence> = Vec::new();
    let mut instructions: Vec<StepLaminateInstruction> = Vec::new();
    let mut validation_properties: Option<StepLaminateValidationProperties> = None;
    let mut saw_meta = false;

    for (rec_id, raw_meta) in meta_items {
        saw_meta = true;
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
                if let Some(p) = opt_non_empty(&kv, "panel") {
                    panel_id = p;
                }
                if let Some(n) = opt_non_empty(&kv, "name") {
                    panel_name = n;
                }
                source_revision = opt_non_empty(&kv, "rev");
            }
            "frame" => {
                local_frame = Some(StepLaminateLocalFrame {
                    frame_id: opt_non_empty(&kv, "id").unwrap_or_else(|| "MAT_FRAME_0".to_owned()),
                    origin_mm: opt_non_empty(&kv, "origin")
                        .and_then(|s| parse_vec3_colon(&s))
                        .unwrap_or([0.0, 0.0, 0.0]),
                    ref_axis: opt_non_empty(&kv, "ref")
                        .and_then(|s| parse_vec3_colon(&s))
                        .unwrap_or([1.0, 0.0, 0.0]),
                    stack_direction: opt_non_empty(&kv, "stack")
                        .and_then(|s| parse_vec3_colon(&s))
                        .unwrap_or([0.0, 0.0, 1.0]),
                });
            }
            "ply" => {
                let ply_id = opt_non_empty(&kv, "id").unwrap_or_default();
                let name = opt_non_empty(&kv, "name").unwrap_or_else(|| ply_id.clone());
                plies.push(StepLaminatePly {
                    ply_id,
                    name,
                    orientation_deg: opt_f64(&kv, "angle").unwrap_or(0.0),
                    thickness_mm: opt_f64(&kv, "t").unwrap_or(0.0),
                    material_ref: opt_non_empty(&kv, "mat"),
                    orientation_frame_id: opt_non_empty(&kv, "frame"),
                    stock_ref: opt_non_empty(&kv, "stock"),
                    boundary_ref: opt_non_empty(&kv, "bound"),
                    support_surface_ref: opt_non_empty(&kv, "surf"),
                    applied_area_mm2: opt_f64(&kv, "area"),
                    material_usage_kg: opt_f64(&kv, "usage"),
                });
            }
            "seq" => {
                let sequence_id = opt_non_empty(&kv, "id").unwrap_or_default();
                let order_index = opt_usize(&kv, "ord").unwrap_or(0);
                let constituent_ids = kv
                    .get("items")
                    .map_or_else(Vec::new, |s| parse_list_pipe(s));
                sequences.push(StepLaminateSequence {
                    sequence_id,
                    order_index,
                    constituent_ids,
                });
            }
            "core" => {
                let core_id = opt_non_empty(&kv, "id").unwrap_or_default();
                let name = opt_non_empty(&kv, "name").unwrap_or_else(|| core_id.clone());
                cores.push(StepLaminateCore {
                    core_id,
                    name,
                    thickness_mm: opt_f64(&kv, "t").unwrap_or(0.0),
                    material_ref: opt_non_empty(&kv, "mat"),
                    density_kg_m3: opt_f64(&kv, "dens"),
                    cell_size_mm: opt_f64(&kv, "cell"),
                    applied_area_mm2: opt_f64(&kv, "area"),
                    material_usage_kg: opt_f64(&kv, "usage"),
                });
            }
            "piece" => {
                ply_pieces.push(StepLaminatePlyPiece {
                    piece_id: opt_non_empty(&kv, "id").unwrap_or_default(),
                    parent_ply_id: opt_non_empty(&kv, "ply").unwrap_or_default(),
                    boundary_ref: opt_non_empty(&kv, "bound"),
                    applied_area_mm2: opt_f64(&kv, "area"),
                    material_usage_kg: opt_f64(&kv, "usage"),
                });
            }
            "zone" => {
                let zone_id = opt_non_empty(&kv, "id").unwrap_or_default();
                let name = opt_non_empty(&kv, "name").unwrap_or_else(|| zone_id.clone());
                zones.push(StepLaminateZone {
                    zone_id,
                    name,
                    active_ply_ids: kv
                        .get("active")
                        .map_or_else(Vec::new, |s| parse_list_pipe(s)),
                    dropped_ply_ids: kv
                        .get("dropped")
                        .map_or_else(Vec::new, |s| parse_list_pipe(s)),
                    stack_direction: opt_non_empty(&kv, "stack")
                        .and_then(|s| parse_vec3_colon(&s))
                        .unwrap_or([0.0, 0.0, 1.0]),
                    boundary_ref: opt_non_empty(&kv, "bound"),
                    material_ref: opt_non_empty(&kv, "mat"),
                    support_surface_ref: opt_non_empty(&kv, "surf"),
                    nominal_thickness_mm: opt_f64(&kv, "t"),
                });
            }
            "occ" => {
                occurrences.push(StepLaminateOccurrence {
                    occurrence_id: opt_non_empty(&kv, "id").unwrap_or_default(),
                    panel_id: opt_non_empty(&kv, "panel").unwrap_or_else(|| panel_id.clone()),
                    transform: opt_non_empty(&kv, "m")
                        .and_then(|s| parse_mat4_colon(&s))
                        .unwrap_or_else(mat4_identity),
                });
            }
            "vp" => {
                validation_properties = Some(StepLaminateValidationProperties {
                    total_thickness_mm: opt_f64(&kv, "t"),
                    ply_count: opt_usize(&kv, "plies"),
                    core_count: opt_usize(&kv, "cores"),
                    ply_piece_count: opt_usize(&kv, "pieces"),
                    applied_area_mm2: opt_f64(&kv, "area"),
                    material_usage_kg: opt_f64(&kv, "usage"),
                    declared_edition: opt_non_empty(&kv, "ed"),
                });
            }
            "inst" => {
                let kind = opt_non_empty(&kv, "kind")
                    .and_then(|k| StepLaminateInstructionKind::from_label(&k))
                    .unwrap_or(StepLaminateInstructionKind::Point);
                let step_entity = opt_non_empty(&kv, "entity")
                    .unwrap_or_else(|| kind.default_step_entity().to_owned());
                let scope_enum = opt_non_empty(&kv, "scope")
                    .and_then(|s| StepLaminateInstructionScope::from_label(&s))
                    .unwrap_or(StepLaminateInstructionScope::Ply);
                let geometry = match kind {
                    StepLaminateInstructionKind::Point => StepLaminateInstructionGeometry::Point {
                        coords_mm: opt_non_empty(&kv, "pt")
                            .and_then(|s| parse_vec3_colon(&s))
                            .unwrap_or([0.0, 0.0, 0.0]),
                    },
                    StepLaminateInstructionKind::Line => StepLaminateInstructionGeometry::Line {
                        start_mm: opt_non_empty(&kv, "p0")
                            .and_then(|s| parse_vec3_colon(&s))
                            .unwrap_or([0.0, 0.0, 0.0]),
                        end_mm: opt_non_empty(&kv, "p1")
                            .and_then(|s| parse_vec3_colon(&s))
                            .unwrap_or([0.0, 0.0, 0.0]),
                    },
                    StepLaminateInstructionKind::Area => {
                        let width_mm = opt_f64(&kv, "w").unwrap_or(0.0);
                        let height_mm = opt_f64(&kv, "h").unwrap_or(0.0);
                        let area_mm2 = opt_f64(&kv, "area").unwrap_or(width_mm * height_mm);
                        StepLaminateInstructionGeometry::Area {
                            origin_mm: opt_non_empty(&kv, "orig")
                                .and_then(|s| parse_vec3_colon(&s))
                                .unwrap_or([0.0, 0.0, 0.0]),
                            width_mm,
                            height_mm,
                            area_mm2,
                        }
                    }
                };
                instructions.push(StepLaminateInstruction {
                    instruction_id: opt_non_empty(&kv, "id").unwrap_or_default(),
                    kind,
                    step_entity,
                    scope: scope_enum,
                    target_ply_id: opt_non_empty(&kv, "ply"),
                    target_zone_id: opt_non_empty(&kv, "zone"),
                    occurrence_id: opt_non_empty(&kv, "occ"),
                    revision: opt_non_empty(&kv, "rev").unwrap_or_else(|| "1".to_owned()),
                    geometry,
                    parameters: kv
                        .get("params")
                        .map_or_else(BTreeMap::new, |s| parse_params_pipe(s)),
                    from_native_e4_entity: false,
                });
            }
            _ => {}
        }
    }

    let meta_inst_ids: BTreeSet<String> = instructions
        .iter()
        .map(|inst| inst.instruction_id.clone())
        .collect();

    let scale = if length_scale_to_mm.is_finite() && length_scale_to_mm > 0.0 {
        length_scale_to_mm
    } else {
        1.0
    };

    let mut saw_native_e4 = false;
    for (rec_id, raw) in e4_entities {
        let Some(partial) = raw
            .partials
            .iter()
            .find(|p| e4_kind_for_entity(&p.name).is_some())
        else {
            continue;
        };
        let Some(kind) = e4_kind_for_entity(&partial.name) else {
            continue;
        };
        saw_native_e4 = true;
        claims.insert(rec_id);
        let inst_id = partial
            .parameters
            .first()
            .and_then(|v| decode_str(exchange, v))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("INST_{rec_id}"));
        if meta_inst_ids.contains(&inst_id) {
            continue;
        }
        let target_ply_id = partial
            .parameters
            .get(1)
            .and_then(|v| decode_str(exchange, v))
            .filter(|s| !s.is_empty());
        let geometry = match kind {
            StepLaminateInstructionKind::Point => {
                let coords = partial
                    .parameters
                    .get(2)
                    .and_then(ValueExt::reference)
                    .and_then(|pid| cartesian_point_coords(exchange, pid))
                    .map_or([0.0, 0.0, 0.0], |p| {
                        [p[0] * scale, p[1] * scale, p[2] * scale]
                    });
                StepLaminateInstructionGeometry::Point { coords_mm: coords }
            }
            StepLaminateInstructionKind::Line => {
                let start = partial
                    .parameters
                    .get(2)
                    .and_then(ValueExt::reference)
                    .and_then(|pid| cartesian_point_coords(exchange, pid))
                    .map_or([0.0, 0.0, 0.0], |p| {
                        [p[0] * scale, p[1] * scale, p[2] * scale]
                    });
                let end = partial
                    .parameters
                    .get(3)
                    .and_then(ValueExt::reference)
                    .and_then(|pid| cartesian_point_coords(exchange, pid))
                    .map_or([0.0, 0.0, 0.0], |p| {
                        [p[0] * scale, p[1] * scale, p[2] * scale]
                    });
                StepLaminateInstructionGeometry::Line {
                    start_mm: start,
                    end_mm: end,
                }
            }
            StepLaminateInstructionKind::Area => {
                let origin = partial
                    .parameters
                    .get(2)
                    .and_then(ValueExt::reference)
                    .and_then(|pid| cartesian_point_coords(exchange, pid))
                    .map_or([0.0, 0.0, 0.0], |p| {
                        [p[0] * scale, p[1] * scale, p[2] * scale]
                    });
                let width_mm = partial
                    .parameters
                    .get(3)
                    .and_then(ValueExt::number)
                    .map_or(0.0, |v| v * scale);
                let height_mm = partial
                    .parameters
                    .get(4)
                    .and_then(ValueExt::number)
                    .map_or(0.0, |v| v * scale);
                StepLaminateInstructionGeometry::Area {
                    origin_mm: origin,
                    width_mm,
                    height_mm,
                    area_mm2: width_mm * height_mm,
                }
            }
        };
        instructions.push(StepLaminateInstruction {
            instruction_id: inst_id,
            kind,
            step_entity: partial.name.to_string(),
            scope: StepLaminateInstructionScope::Ply,
            target_ply_id,
            target_zone_id: None,
            occurrence_id: None,
            revision: "1".to_owned(),
            geometry,
            parameters: BTreeMap::new(),
            from_native_e4_entity: true,
        });
    }

    let mut record = if saw_meta {
        StepLaminateRecord {
            id: laminate_identity(&scope),
            scope,
            panel_id,
            panel_name,
            source_revision,
            local_frame,
            sequences,
            plies,
            cores,
            ply_pieces,
            zones,
            occurrences,
            instructions,
            validation_properties,
            diagnostics: Vec::new(),
        }
    } else if let Some(mut native) = decode_native_part21_layup(exchange) {
        native.instructions = instructions;
        native
    } else {
        StepLaminateRecord {
            id: laminate_identity(&scope),
            scope,
            panel_id,
            panel_name,
            source_revision,
            local_frame,
            sequences,
            plies,
            cores,
            ply_pieces,
            zones,
            occurrences,
            instructions,
            validation_properties,
            diagnostics: Vec::new(),
        }
    };

    if record.is_empty() && !saw_native_e4 {
        return LaminateDecodeOutput {
            records: Vec::new(),
            claims,
            losses: Vec::new(),
        };
    }

    let mut diags = validate_laminate(&record);
    if saw_native_e4 && !schema_supports_e4_instructions(exchange) {
        let schema_name = exchange.schema_identifiers().next().unwrap_or("unknown");
        diags.push(StepLaminateDiagnostic {
            code: "laminate.schema-mismatch".to_owned(),
            affected_object: format!("panel:{}", record.panel_id),
            message: format!(
                "AP242 E4 composite instruction entity appears under declared schema '{schema_name}', which does not define E4 composite specification entities"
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

    LaminateDecodeOutput {
        records: vec![record],
        claims,
        losses,
    }
}

/// Stores decoded laminate records in `native.step.laminate`.
pub(super) fn store_native(
    ir: &mut CadIr,
    token: NativeToken,
    records: &[StepLaminateRecord],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if !ctx.wants_native(crate::dialect::registry_ids::FORMAT) || records.is_empty() {
        return Ok(());
    }
    ir.native
        .own_mut(token)
        .set_arena(ctx, crate::native::LAMINATE_ARENA, records)?;
    Ok(())
}
