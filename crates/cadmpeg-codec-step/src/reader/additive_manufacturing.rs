// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 reader for AP242 additive manufacturing build layouts (`#5574`).
//!
//! Decodes AP242 Edition 3/4 additive build setup entities and
//! `cadmpeg.additive.v1:` round-trip metadata items into
//! `native.step.additive_manufacturing`, leaving non-additive assemblies
//! untouched. Flags schema mismatches when AP242-E3/E4 additive entities
//! appear under an earlier declared schema (`AP203`, `AP214`, `AP242-E1`,
//! `AP242-E2`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::additive_manufacturing::{
    additive_identity, canonicalize_record, mat4_identity, validate_additive_build,
    StepAdditiveBuildPlacement, StepAdditiveBuildPlatform, StepAdditiveDiagnostic,
    StepAdditiveManufacturingRecord, StepAdditiveProcessMetadata, StepAdditiveProductDefinition,
    StepAdditiveResourceRole, StepAdditiveShapeRef, StepAdditiveShapeRole,
    StepAdditiveSupportRelationship, StepAdditiveSupportRole,
};
use crate::loss::StepLossCode;
use crate::parse::schema_identifier::split_schema_identifier;
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::{RecordExt, ValueExt};

pub(super) struct AdditiveDecodeOutput {
    pub(super) records: Vec<StepAdditiveManufacturingRecord>,
    pub(super) claims: Claims,
    pub(super) losses: Vec<LossNote>,
}

const META_PREFIX: &str = "cadmpeg.additive.v1:";

/// Part 21 entity types defined in AP242 Edition 3 & Edition 4 for additive
/// manufacturing build layouts. Ordinary product assembly entities are
/// deliberately excluded.
const TRIGGER_ENTITIES: &[&str] = &[
    "ADDITIVE_MANUFACTURING_SETUP",
    "ADDITIVE_MANUFACTURING_SETUP_RELATIONSHIP",
    "ADDITIVE_MANUFACTURING_BUILD_PLATE_RELATIONSHIP",
    "ADDITIVE_MANUFACTURING_SETUP_WORKPIECE_RELATIONSHIP",
    "ADDITIVE_MANUFACTURING_SUPPORT_STRUCTURE_GEOMETRY_RELATIONSHIP",
    "ADDITIVE_MANUFACTURING_FEATURE",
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

fn parse_vec2_csv(raw: &str) -> Option<[f64; 2]> {
    let mut vals = Vec::with_capacity(2);
    for part in raw.split(',') {
        let v = part.trim().parse::<f64>().ok()?;
        if !v.is_finite() {
            return None;
        }
        vals.push(v);
    }
    if vals.len() != 2 {
        return None;
    }
    Some([vals[0], vals[1]])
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

/// Checks whether the declared `FILE_SCHEMA` supports AP242 Edition 3/4
/// additive manufacturing build setup entities.
pub(crate) fn schema_supports_additive_manufacturing(exchange: &Exchange) -> bool {
    let Some(schema) = exchange.schema_identifiers().next() else {
        return true;
    };
    let Some((name, arcs_opt)) = split_schema_identifier(schema) else {
        return true;
    };
    let upper = name.to_ascii_uppercase();
    if upper.contains("CONFIG_CONTROL_DESIGN")
        || upper.contains("AP203_")
        || upper.contains("AUTOMOTIVE_DESIGN")
    {
        return false;
    }
    if upper.contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF") {
        if let Some(raw_arcs) = arcs_opt {
            if let Some(arcs) = parse_oid_arcs(raw_arcs) {
                if arcs == [1, 0, 10303, 442, 1, 1, 4] || arcs == [1, 0, 10303, 442, 3, 1, 4] {
                    return false;
                }
            }
        }
    }
    true
}

fn diag_to_loss(diag: &StepAdditiveDiagnostic) -> Option<LossNote> {
    let code = match diag.code.as_str() {
        "additive.missing-placement-target" => StepLossCode::AdditiveMissingPlacementTarget,
        "additive.ambiguous-support-target" => StepLossCode::AdditiveAmbiguousSupportTarget,
        "additive.shape-role-conflated" => StepLossCode::AdditiveShapeRoleConflated,
        "additive.setup-reduced" => StepLossCode::AdditiveSetupReduced,
        "additive.schema-unavailable" => StepLossCode::AdditiveSchemaUnavailable,
        "additive.schema-mismatch" => StepLossCode::AdditiveSchemaMismatch,
        _ => return None,
    };
    Some(code.note(diag.message.clone()))
}

fn entity_label_for_ref(exchange: &Exchange, value: Option<&Value>) -> String {
    let Some(val) = value else {
        return String::new();
    };
    if let Some(s) = decode_str(exchange, val) {
        return s;
    }
    let Some(id) = val.reference() else {
        return String::new();
    };
    let Some(raw) = exchange.records().get(id) else {
        return String::new();
    };
    raw.partials
        .first()
        .parameters
        .first()
        .and_then(|v| decode_str(exchange, v))
        .unwrap_or_else(|| format!("#{id}"))
}

pub(super) fn decode(
    _input: &[u8],
    exchange: &Exchange,
    _length_scale_to_mm: f64,
) -> AdditiveDecodeOutput {
    let mut claims = Claims::default();
    let mut has_trigger = false;
    let mut meta_items: Vec<(u64, String)> = Vec::new();
    let mut triggered_entities: Vec<(u64, &RawRecord)> = Vec::new();

    for (id, record) in exchange.records() {
        if has_any_partial(record, TRIGGER_ENTITIES) {
            has_trigger = true;
            triggered_entities.push((*id, record));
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
        return AdditiveDecodeOutput {
            records: Vec::new(),
            claims,
            losses: Vec::new(),
        };
    }

    let mut scope = String::from("additive_build");
    let mut setup_id = String::from("SETUP_1");
    let mut product_definitions: Vec<StepAdditiveProductDefinition> = Vec::new();
    let mut build_platforms: Vec<StepAdditiveBuildPlatform> = Vec::new();
    let mut build_placements: Vec<StepAdditiveBuildPlacement> = Vec::new();
    let mut support_relationships: Vec<StepAdditiveSupportRelationship> = Vec::new();
    let mut process_metadata: Option<StepAdditiveProcessMetadata> = None;

    let mut meta_platform_ids: BTreeSet<String> = BTreeSet::new();
    let mut meta_placement_ids: BTreeSet<String> = BTreeSet::new();
    let mut meta_support_ids: BTreeSet<String> = BTreeSet::new();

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
                if let Some(sid) = opt_non_empty(&kv, "setup") {
                    setup_id = sid;
                }
            }
            "prod" => {
                let product_id = opt_non_empty(&kv, "id").unwrap_or_default();
                let name = opt_non_empty(&kv, "name").unwrap_or_else(|| product_id.clone());
                let source_revision = opt_non_empty(&kv, "rev").unwrap_or_default();
                let nominal_dimensions_mm = opt_non_empty(&kv, "dim")
                    .and_then(|s| parse_vec3_csv(&s))
                    .unwrap_or([0.0, 0.0, 0.0]);
                let design_link = opt_non_empty(&kv, "link").unwrap_or_default();
                let exact_shape_ref = opt_non_empty(&kv, "exact_id").map(|shape_id| {
                    let role = opt_non_empty(&kv, "exact_role")
                        .and_then(|r| StepAdditiveShapeRole::from_label(&r))
                        .unwrap_or(StepAdditiveShapeRole::ExactBrep);
                    StepAdditiveShapeRef {
                        shape_id,
                        role,
                        representation_ref: opt_non_empty(&kv, "exact_ref").unwrap_or_default(),
                        format_note: opt_non_empty(&kv, "exact_fmt"),
                    }
                });
                let tessellated_shape_ref = opt_non_empty(&kv, "tess_id").map(|shape_id| {
                    let role = opt_non_empty(&kv, "tess_role")
                        .and_then(|r| StepAdditiveShapeRole::from_label(&r))
                        .unwrap_or(StepAdditiveShapeRole::Tessellated);
                    StepAdditiveShapeRef {
                        shape_id,
                        role,
                        representation_ref: opt_non_empty(&kv, "tess_ref").unwrap_or_default(),
                        format_note: opt_non_empty(&kv, "tess_fmt"),
                    }
                });
                product_definitions.push(StepAdditiveProductDefinition {
                    product_id,
                    name,
                    source_revision,
                    nominal_dimensions_mm,
                    design_link,
                    exact_shape_ref,
                    tessellated_shape_ref,
                });
            }
            "plate" => {
                let platform_id = opt_non_empty(&kv, "id").unwrap_or_default();
                let name = opt_non_empty(&kv, "name").unwrap_or_else(|| platform_id.clone());
                let dimensions_mm = opt_non_empty(&kv, "dim")
                    .and_then(|s| parse_vec2_csv(&s))
                    .unwrap_or([0.0, 0.0]);
                let placement = opt_non_empty(&kv, "m")
                    .and_then(|s| parse_mat4_csv(&s))
                    .unwrap_or_else(mat4_identity);
                if !platform_id.is_empty() {
                    meta_platform_ids.insert(platform_id.clone());
                }
                build_platforms.push(StepAdditiveBuildPlatform {
                    platform_id,
                    name,
                    resource_role: StepAdditiveResourceRole::ProcessResource,
                    dimensions_mm,
                    placement,
                    material_spec: opt_non_empty(&kv, "mat"),
                    surface_finish: opt_non_empty(&kv, "surf"),
                });
            }
            "place" => {
                let placement_id = opt_non_empty(&kv, "id").unwrap_or_default();
                let product_id = opt_non_empty(&kv, "prod").unwrap_or_default();
                let platform_id = opt_non_empty(&kv, "plate");
                let transform = opt_non_empty(&kv, "m")
                    .and_then(|s| parse_mat4_csv(&s))
                    .unwrap_or_else(mat4_identity);
                let build_orientation_deg = opt_non_empty(&kv, "orient")
                    .and_then(|s| parse_vec3_csv(&s))
                    .unwrap_or([0.0, 0.0, 0.0]);
                let source_revision = opt_non_empty(&kv, "rev").unwrap_or_default();
                if !placement_id.is_empty() {
                    meta_placement_ids.insert(placement_id.clone());
                }
                build_placements.push(StepAdditiveBuildPlacement {
                    placement_id,
                    product_id,
                    platform_id,
                    transform,
                    build_orientation_deg,
                    source_revision,
                });
            }
            "support" => {
                let support_id = opt_non_empty(&kv, "id").unwrap_or_default();
                let geometry_ref = opt_non_empty(&kv, "geom").unwrap_or_default();
                let target_placement_id = opt_non_empty(&kv, "target").unwrap_or_default();
                let support_role = opt_non_empty(&kv, "role")
                    .map_or(StepAdditiveSupportRole::Anchor, |r| {
                        StepAdditiveSupportRole::from_label(&r)
                    });
                if !support_id.is_empty() {
                    meta_support_ids.insert(support_id.clone());
                }
                support_relationships.push(StepAdditiveSupportRelationship {
                    support_id,
                    resource_role: StepAdditiveResourceRole::ProcessResource,
                    geometry_ref,
                    target_placement_id,
                    support_role,
                    notes: opt_non_empty(&kv, "notes"),
                });
            }
            "proc" => {
                let process_type = opt_non_empty(&kv, "type").unwrap_or_default();
                process_metadata = Some(StepAdditiveProcessMetadata {
                    process_type,
                    layer_thickness_mm: opt_f64(&kv, "layer"),
                    material_spec: opt_non_empty(&kv, "mat"),
                    notes: opt_non_empty(&kv, "notes"),
                });
            }
            _ => {}
        }
    }

    let saw_entity_trigger = !triggered_entities.is_empty();
    for (rec_id, raw) in triggered_entities {
        claims.insert(rec_id);
        if let Some(partial) = raw.partial("ADDITIVE_MANUFACTURING_SETUP") {
            if let Some(name) = partial
                .parameters
                .first()
                .and_then(|v| decode_str(exchange, v))
                .filter(|s| !s.is_empty())
            {
                if setup_id == "SETUP_1" {
                    setup_id = name;
                }
            }
        }
        if let Some(partial) = raw.partial("ADDITIVE_MANUFACTURING_BUILD_PLATE_RELATIONSHIP") {
            let platform_id = partial
                .parameters
                .first()
                .and_then(|v| decode_str(exchange, v))
                .unwrap_or_else(|| format!("plate_{rec_id}"));
            if !meta_platform_ids.contains(&platform_id) {
                build_platforms.push(StepAdditiveBuildPlatform {
                    platform_id: platform_id.clone(),
                    name: platform_id,
                    resource_role: StepAdditiveResourceRole::ProcessResource,
                    dimensions_mm: [0.0, 0.0],
                    placement: mat4_identity(),
                    material_spec: None,
                    surface_finish: None,
                });
            }
        }
        if let Some(partial) = raw.partial("ADDITIVE_MANUFACTURING_SETUP_WORKPIECE_RELATIONSHIP") {
            let placement_id = partial
                .parameters
                .first()
                .and_then(|v| decode_str(exchange, v))
                .unwrap_or_else(|| format!("place_{rec_id}"));
            if !meta_placement_ids.contains(&placement_id) {
                let target_product = entity_label_for_ref(exchange, partial.parameters.get(3));
                build_placements.push(StepAdditiveBuildPlacement {
                    placement_id,
                    product_id: target_product,
                    platform_id: None,
                    transform: mat4_identity(),
                    build_orientation_deg: [0.0, 0.0, 0.0],
                    source_revision: String::new(),
                });
            }
        }
        if let Some(partial) =
            raw.partial("ADDITIVE_MANUFACTURING_SUPPORT_STRUCTURE_GEOMETRY_RELATIONSHIP")
        {
            let support_id = partial
                .parameters
                .first()
                .and_then(|v| decode_str(exchange, v))
                .unwrap_or_else(|| format!("support_{rec_id}"));
            if !meta_support_ids.contains(&support_id) {
                let geom_ref = entity_label_for_ref(exchange, partial.parameters.get(2));
                let target_placement = entity_label_for_ref(exchange, partial.parameters.get(3));
                support_relationships.push(StepAdditiveSupportRelationship {
                    support_id,
                    resource_role: StepAdditiveResourceRole::ProcessResource,
                    geometry_ref: geom_ref,
                    target_placement_id: target_placement,
                    support_role: StepAdditiveSupportRole::Anchor,
                    notes: None,
                });
            }
        }
        if let Some(partial) = raw.partial("ADDITIVE_MANUFACTURING_FEATURE") {
            if process_metadata.is_none() {
                let feature_name = partial
                    .parameters
                    .first()
                    .and_then(|v| decode_str(exchange, v))
                    .unwrap_or_default();
                process_metadata = Some(StepAdditiveProcessMetadata {
                    process_type: feature_name,
                    layer_thickness_mm: None,
                    material_spec: None,
                    notes: None,
                });
            }
        }
    }

    let mut record = StepAdditiveManufacturingRecord {
        id: additive_identity(&scope),
        scope,
        setup_id,
        product_definitions,
        build_platforms,
        build_placements,
        support_relationships,
        process_metadata,
        diagnostics: Vec::new(),
    };

    if record.is_empty() && !saw_entity_trigger {
        return AdditiveDecodeOutput {
            records: Vec::new(),
            claims,
            losses: Vec::new(),
        };
    }

    let mut diags = validate_additive_build(&record);
    if !schema_supports_additive_manufacturing(exchange) {
        let schema_name = exchange.schema_identifiers().next().unwrap_or("unknown");
        diags.push(StepAdditiveDiagnostic {
            code: "additive.schema-mismatch".to_owned(),
            affected_object: format!("setup:{}", record.setup_id),
            message: format!(
                "additive manufacturing setup '{}' appears under declared schema '{schema_name}', which does not define AP242-E3/E4 additive build entities",
                record.setup_id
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

    AdditiveDecodeOutput {
        records: vec![record],
        claims,
        losses,
    }
}

/// Stores decoded additive manufacturing records in `native.step.additive_manufacturing`.
pub(super) fn store_native(
    ir: &mut CadIr,
    token: NativeToken,
    records: &[StepAdditiveManufacturingRecord],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if !ctx.wants_native(crate::dialect::registry_ids::FORMAT) || records.is_empty() {
        return Ok(());
    }
    ir.native.own_mut(token).set_arena(
        ctx,
        crate::native::ADDITIVE_MANUFACTURING_ARENA,
        records,
    )?;
    Ok(())
}
