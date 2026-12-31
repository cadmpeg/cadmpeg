// SPDX-License-Identifier: Apache-2.0
//! File-local Extensible Storage schema catalog read from `Global/Latest`.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::reader::{decode_graph, EsCatalog, EsField, EsSchema, GraphLimits, ObjectGraph};
use crate::schema::Schema;
use crate::value::{format_guid, FieldValue};

// resource-cap: MAX_GLOBAL_LATEST_BYTES = 2
const MAX_GLOBAL_LATEST_BYTES: usize = 64 * 1024 * 1024;

/// Decodes the Extensible Storage catalog from an inflated `Global/Latest`
/// stream. Older releases lacking `ESSchemaStorage` yield an empty catalog.
pub(crate) fn decode_catalog(
    ctx: Option<&DecodeContext<'_>>,
    bytes: &[u8],
    schema: &Schema,
) -> Result<Result<EsCatalog, String>, CodecError> {
    if schema.named("ESSchemaStorage").is_none() {
        return Ok(Ok(EsCatalog::default()));
    }
    if bytes.len() < 6 || bytes.len() > MAX_GLOBAL_LATEST_BYTES {
        return Ok(Err(format!(
            "`Global/Latest` size {} outside catalog bounds",
            bytes.len()
        )));
    }
    let body = &bytes[..bytes.len() - 4];
    if bytes[bytes.len() - 4..] != [0_u8; 4] {
        return Ok(Err("`Global/Latest` footer is not zero".into()));
    }
    let limits = GraphLimits::for_body_len(body.len());
    let graph = match decode_graph(ctx, body, schema, None, &limits)? {
        Ok(g) => g,
        Err(err) => return Ok(Err(format!("`Global/Latest` graph decode failed: {err}"))),
    };
    Ok(from_graph(&graph))
}

fn from_graph(graph: &ObjectGraph) -> Result<EsCatalog, String> {
    let root = graph.objects.first().ok_or("empty global graph")?;
    if root.class_name.as_ref() != "ADocument" {
        return Err(format!(
            "expected ADocument root in `Global/Latest`, found `{}`",
            root.class_name
        ));
    }
    let mgr_ptr = root
        .fields
        .ptr_field("m_pAppInfoManager")
        .ok_or("missing ADocument.m_pAppInfoManager")?;
    let mgr_idx = graph
        .follow(0, mgr_ptr)
        .ok_or("unresolved ADocument.m_pAppInfoManager")?;
    let mgr = &graph.objects[mgr_idx];
    if mgr.class_name.as_ref() != "AppInfoManager" {
        return Err(format!(
            "expected AppInfoManager, found `{}`",
            mgr.class_name
        ));
    }
    let app_infos = mgr
        .fields
        .array_field("m_appInfoArr")
        .ok_or("missing AppInfoManager.m_appInfoArr")?;

    let mut storage_indices = Vec::new();
    for item in app_infos {
        let Some(ptr) = item.as_ptr() else {
            continue;
        };
        if ptr.is_null() {
            continue;
        }
        let target = graph
            .follow(mgr_idx, ptr)
            .ok_or("unresolved AppInfoManager entry")?;
        if graph.objects[target].class_name.as_ref() == "ESSchemaStorage" {
            storage_indices.push(target);
        }
    }
    if storage_indices.is_empty() {
        return Ok(EsCatalog::default());
    }
    if storage_indices.len() != 1 {
        return Err("ambiguous ESSchemaStorage count".into());
    }
    let storage = &graph.objects[storage_indices[0]].fields;
    let old_map = storage.get("m_storedSchemas");
    let new_map = storage.get("m_schemaUsageMap");
    let (rows, is_usage_map) = match (old_map, new_map) {
        (Some(v), None) => (v.as_array().ok_or("m_storedSchemas not an array")?, false),
        (None, Some(v)) => (v.as_array().ok_or("m_schemaUsageMap not an array")?, true),
        _ => return Err("ESSchemaStorage lacks unambiguous schema map".into()),
    };

    let mut catalog = EsCatalog::default();
    for row in rows {
        let row_obj = row.as_obj().ok_or("ES map row is not an object")?;
        let key_guid = row_obj
            .get("first")
            .and_then(FieldValue::as_guid_deep)
            .ok_or("ES map key GUID missing")?;
        let second = row_obj.get("second").ok_or("ES map value missing")?;
        let schema_val = if is_usage_map {
            second
                .get("m_schema")
                .ok_or("ES usage entry missing m_schema")?
        } else {
            second
        };
        let schema_obj = schema_val.as_obj().ok_or("ES schema value not an object")?;
        let schema_guid = schema_obj
            .get("m_guid")
            .and_then(FieldValue::as_guid_deep)
            .ok_or("ES schema m_guid missing")?;
        if key_guid != schema_guid {
            return Err("ES map key GUID disagrees with schema GUID".into());
        }
        let name = schema_obj
            .str_field("m_schemaName")
            .ok_or("ES m_schemaName missing")?
            .to_owned();
        let field_rows = schema_obj
            .array_field("m_fields")
            .ok_or("ES m_fields missing")?;
        let mut fields = Vec::with_capacity(field_rows.len());
        for fval in field_rows {
            let fobj = fval.as_obj().ok_or("ES field not an object")?;
            let index = fobj
                .get("m_entryIndex")
                .and_then(FieldValue::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or("ES m_entryIndex invalid")?;
            let fname = fobj
                .str_field("m_fieldName")
                .ok_or("ES m_fieldName missing")?
                .to_owned();
            let type_name = fobj
                .str_field("m_fieldTypeName")
                .ok_or("ES m_fieldTypeName missing")?
                .to_owned();
            let container_type = fobj
                .i64_field("m_containerType")
                .and_then(|v| i32::try_from(v).ok())
                .ok_or("ES m_containerType invalid")?;
            let sub_raw = fobj
                .get("m_subSchemaGUID")
                .and_then(FieldValue::as_guid_deep)
                .unwrap_or([0_u8; 16]);
            let subschema_guid = (sub_raw != [0_u8; 16]).then(|| format_guid(sub_raw));
            let spec_type_id = match (fobj.get("m_specTypeId"), fobj.get("m_unitType")) {
                (Some(spec), _) => spec
                    .get("m_typeId")
                    .and_then(FieldValue::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                (None, Some(_) | None) => None,
            };
            fields.push(EsField {
                index,
                name: fname,
                type_name,
                container_type,
                subschema_guid,
                spec_type_id,
            });
        }
        fields.sort_by_key(|f| f.index);
        catalog.insert(EsSchema {
            guid: format_guid(schema_guid),
            name,
            fields,
        })?;
    }
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;
    use crate::test_support::SchemaBuilder;

    #[test]
    fn decodes_empty_es_catalog_and_charges_decode_budget() {
        let mut sb = SchemaBuilder::new(true);
        let mgr = sb.add_class("AppInfoManager", 0, &[("m_appInfoArr", 0x510e, None)]);
        let adoc = sb.add_class("ADocument", 0, &[("m_pAppInfoManager", 0x010e, None)]);
        sb.add_class("ESSchemaStorage", 0, &[]);
        let sch = schema::parse(None, &sb.finish()).unwrap().unwrap();

        let mut raw = Vec::new();
        raw.extend_from_slice(&adoc.to_le_bytes());
        raw.extend_from_slice(&1_u32.to_le_bytes()); // ptr to AppInfoManager
        raw.extend_from_slice(&mgr.to_le_bytes());
        raw.extend_from_slice(&0_u32.to_le_bytes()); // empty m_appInfoArr
        raw.extend_from_slice(&0_u32.to_le_bytes()); // footer

        let cat = decode_catalog(None, &raw, &sch).unwrap().unwrap();
        assert!(cat.schemas.is_empty());

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        policy.limits.max_retained_bytes = 4;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let err = decode_catalog(Some(&ctx), &raw, &sch).expect_err("budget refusal");
        assert!(matches!(err, CodecError::ResourceLimit(_)), "got {err:?}");
    }
}
