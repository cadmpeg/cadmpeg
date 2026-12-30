// SPDX-License-Identifier: Apache-2.0
//! Extensible Storage (add-in data) extraction and native record emission.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::writer::{CanonicalArray, CanonicalObject, CanonicalWriter};
use cadmpeg_ir::native::NativeRecord;
use cadmpeg_ir::report::loss::LossNote;

use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::model::{ElementSummary, EsEntityEntry, EsFieldEntry, EsFieldValue, RvtModel};
use crate::reader::EsCatalog;
use crate::reader::ObjectGraph;
use crate::value::{format_guid, FieldValue};

// resource-cap: MAX_ES_NEST_DEPTH = 2
const MAX_ES_NEST_DEPTH: usize = 8;

/// Captures every `ESEntityCell` entity stored on an element graph.
pub(crate) fn capture_element_es(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    es_catalog: &EsCatalog,
    model: &mut RvtModel,
) {
    let mut visited = BTreeSet::new();
    for (cell_idx, obj) in graph.objects.iter().enumerate() {
        if obj.class_name.as_ref() != "ESEntityCell" {
            continue;
        }
        let Some(entries) = obj.field("m_entityMap").and_then(FieldValue::as_array) else {
            continue;
        };
        for pair in entries {
            let Some(pair_obj) = pair.as_obj() else {
                continue;
            };
            let Some(guid_raw) = pair_obj.get("first").and_then(FieldValue::as_guid_deep) else {
                continue;
            };
            let guid = format_guid(guid_raw);
            let Some(blob) = pair_obj.get("second").and_then(|v| v.get("m_blob")) else {
                continue;
            };
            let schema_name = es_catalog
                .get(&guid)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            match blob {
                FieldValue::EsEntityRef {
                    schema_guid: Some(target_guid),
                    offset,
                } => {
                    let tguid = format_guid(*target_guid);
                    if tguid != guid {
                        continue;
                    }
                    let Some(target_idx) = graph.follow_offset(cell_idx, *offset) else {
                        continue;
                    };
                    if let Some(fields) = decode_entity_fields(
                        graph,
                        target_idx,
                        &guid,
                        es_catalog,
                        MAX_ES_NEST_DEPTH,
                        &mut visited,
                    ) {
                        model.es_entities.push(EsEntityEntry {
                            owner_id: elem.id,
                            owner_class: elem.class_name.clone(),
                            schema_guid: guid,
                            schema_name,
                            present: true,
                            fields,
                        });
                    }
                }
                FieldValue::EsEntityRef {
                    schema_guid: None, ..
                } => {
                    model.es_entities.push(EsEntityEntry {
                        owner_id: elem.id,
                        owner_class: elem.class_name.clone(),
                        schema_guid: guid,
                        schema_name,
                        present: false,
                        fields: Vec::new(),
                    });
                }
                _ => {}
            }
        }
    }
}

fn decode_entity_fields(
    graph: &ObjectGraph,
    entity_idx: usize,
    schema_guid: &str,
    es_catalog: &EsCatalog,
    depth: usize,
    visited: &mut BTreeSet<usize>,
) -> Option<Vec<EsFieldEntry>> {
    let next_depth = depth.checked_sub(1)?;
    if !visited.insert(entity_idx) {
        return None;
    }
    let obj = graph.objects.get(entity_idx)?;
    if obj.class_name.as_ref() != "ExtensibleStorageEntity" {
        visited.remove(&entity_idx);
        return None;
    }
    let schema = es_catalog.get(schema_guid);
    let mut out = Vec::with_capacity(obj.fields.keys.len());

    if let Some(schema) = schema {
        for sf in &schema.fields {
            let value = obj.field(&sf.name).map_or(EsFieldValue::Null, |v| {
                convert_es_value(graph, entity_idx, v, es_catalog, next_depth, visited)
            });
            out.push(EsFieldEntry {
                name: sf.name.clone(),
                type_name: sf.type_name.clone(),
                container_type: sf.container_type,
                value,
            });
        }
    } else {
        for (name, raw_val) in obj.fields.iter() {
            let value =
                convert_es_value(graph, entity_idx, raw_val, es_catalog, next_depth, visited);
            out.push(EsFieldEntry {
                name: name.to_owned(),
                type_name: String::new(),
                container_type: 0,
                value,
            });
        }
    }

    visited.remove(&entity_idx);
    Some(out)
}

fn convert_es_value(
    graph: &ObjectGraph,
    owner_idx: usize,
    val: &FieldValue,
    es_catalog: &EsCatalog,
    depth: usize,
    visited: &mut BTreeSet<usize>,
) -> EsFieldValue {
    match val {
        FieldValue::Null => EsFieldValue::Null,
        FieldValue::Bool(b) => EsFieldValue::Bool(*b),
        FieldValue::Char(_)
        | FieldValue::I16(_)
        | FieldValue::I32(_)
        | FieldValue::U32(_)
        | FieldValue::I64(_) => val.as_i64().map_or(EsFieldValue::Null, EsFieldValue::Int),
        FieldValue::F32(_) | FieldValue::F64(_) => val
            .as_f64()
            .filter(|v| v.is_finite())
            .map_or(EsFieldValue::Null, EsFieldValue::Float),
        FieldValue::Str(s) => EsFieldValue::Text(s.to_string()),
        FieldValue::Guid(g) => EsFieldValue::Text(format_guid(*g)),
        FieldValue::EsEntityRef {
            schema_guid: Some(g),
            offset,
        } => {
            let tguid = format_guid(*g);
            let target = graph.follow_offset(owner_idx, *offset);
            if let Some(target_idx) = target {
                if let Some(fields) =
                    decode_entity_fields(graph, target_idx, &tguid, es_catalog, depth, visited)
                {
                    return EsFieldValue::Entity {
                        schema_guid: tguid,
                        fields,
                    };
                }
            }
            EsFieldValue::Null
        }
        FieldValue::EsEntityRef {
            schema_guid: None, ..
        } => EsFieldValue::Null,
        FieldValue::Array(items) => {
            let Some(next_depth) = depth.checked_sub(1) else {
                return EsFieldValue::Null;
            };
            EsFieldValue::List(
                items
                    .iter()
                    .map(|it| {
                        convert_es_value(graph, owner_idx, it, es_catalog, next_depth, visited)
                    })
                    .collect(),
            )
        }
        FieldValue::Bytes(bytes) => EsFieldValue::List(
            bytes
                .iter()
                .map(|&b| EsFieldValue::Int(i64::from(b)))
                .collect(),
        ),
        FieldValue::Object(obj) => {
            let Some(next_depth) = depth.checked_sub(1) else {
                return EsFieldValue::Null;
            };
            if let Some(inner) = obj.get("m_blob") {
                return convert_es_value(graph, owner_idx, inner, es_catalog, next_depth, visited);
            }
            if let Some(eid) = val.as_elem_id() {
                return EsFieldValue::ElementId(eid);
            }
            if let (Some(first), Some(second)) = (obj.get("first"), obj.get("second")) {
                return EsFieldValue::Pair(
                    Box::new(convert_es_value(
                        graph, owner_idx, first, es_catalog, next_depth, visited,
                    )),
                    Box::new(convert_es_value(
                        graph, owner_idx, second, es_catalog, next_depth, visited,
                    )),
                );
            }
            if let Some(g) = val.as_guid_deep() {
                return EsFieldValue::Text(format_guid(g));
            }
            EsFieldValue::Null
        }
        FieldValue::Pointer(_) | FieldValue::ClassDefRef => EsFieldValue::Null,
    }
}

/// Builds canonical native records for Extensible Storage schemas and entities.
pub(crate) fn build_es_native_records(
    ctx: &DecodeContext<'_>,
    es_catalog: &EsCatalog,
    model: &RvtModel,
    losses: &mut Vec<LossNote>,
) -> Result<(Vec<NativeRecord>, Vec<NativeRecord>), CodecError> {
    let mut schema_records = Vec::with_capacity(es_catalog.schemas.len());
    for (idx, schema) in es_catalog.schemas.values().enumerate() {
        let id = ids::attribute_id(DocKey::Main, u64::try_from(idx).unwrap_or(0), "es-schema");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 256);
        {
            let mut root = rec.root();
            root.array("fields", |arr| {
                for f in &schema.fields {
                    arr.object(|o| {
                        o.i64("container_type", i64::from(f.container_type));
                        o.u64("index", u64::from(f.index));
                        o.str("name", &f.name);
                        if let Some(spec) = &f.spec_type_id {
                            o.str("spec_type_id", spec);
                        }
                        if let Some(sub) = &f.subschema_guid {
                            o.str("subschema_guid", sub);
                        }
                        o.str("type_name", &f.type_name);
                    });
                }
            });
            root.str("guid", &schema.guid);
            root.str("name", &schema.name);
        }
        if let Some(nr) = crate::params::emit::finish_native_record(
            ctx,
            &id_str,
            rec,
            RvtLossCode::EsCatalogUnreadable,
            losses,
        )? {
            schema_records.push(nr);
        }
    }

    let mut entity_records = Vec::with_capacity(model.es_entities.len());
    for (idx, ent) in model.es_entities.iter().enumerate() {
        let id = ids::attribute_id(DocKey::Main, ent.owner_id, &format!("es{idx}"));
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 256);
        {
            let mut root = rec.root();
            root.array("fields", |arr| {
                for f in &ent.fields {
                    arr.object(|o| write_es_field(o, f));
                }
            });
            root.str("owner_class", &ent.owner_class);
            root.u64("owner_id", ent.owner_id);
            root.bool("present", ent.present);
            root.str("schema_guid", &ent.schema_guid);
            root.str("schema_name", &ent.schema_name);
        }
        if let Some(nr) = crate::params::emit::finish_native_record(
            ctx,
            &id_str,
            rec,
            RvtLossCode::EsCatalogUnreadable,
            losses,
        )? {
            entity_records.push(nr);
        }
    }

    Ok((schema_records, entity_records))
}

fn write_es_field(o: &mut CanonicalObject<'_>, field: &EsFieldEntry) {
    o.i64("container_type", i64::from(field.container_type));
    o.str("name", &field.name);
    o.str("type_name", &field.type_name);
    o.object("value", |vo| write_es_value_obj(vo, &field.value));
}

fn write_es_value_obj(o: &mut CanonicalObject<'_>, val: &EsFieldValue) {
    match val {
        EsFieldValue::Null => {
            o.str("kind", "null");
        }
        EsFieldValue::Bool(b) => {
            o.str("kind", "bool");
            o.bool("v", *b);
        }
        EsFieldValue::Int(n) => {
            o.str("kind", "int");
            o.i64("v", *n);
        }
        EsFieldValue::Float(f) => {
            o.str("kind", "float");
            o.f64("v", *f);
        }
        EsFieldValue::Text(s) => {
            o.str("kind", "text");
            o.str("v", s);
        }
        EsFieldValue::ElementId(id) => {
            o.str("kind", "element_id");
            o.i64("v", *id);
        }
        EsFieldValue::List(items) => {
            o.str("kind", "list");
            o.array("v", |arr| write_es_list(arr, items));
        }
        EsFieldValue::Pair(a, b) => {
            o.object("first", |fo| write_es_value_obj(fo, a));
            o.str("kind", "pair");
            o.object("second", |so| write_es_value_obj(so, b));
        }
        EsFieldValue::Entity {
            schema_guid,
            fields,
        } => {
            o.array("fields", |arr| {
                for f in fields {
                    arr.object(|fo| write_es_field(fo, f));
                }
            });
            o.str("kind", "entity");
            o.str("schema_guid", schema_guid);
        }
    }
}

fn write_es_list(arr: &mut CanonicalArray<'_>, items: &[EsFieldValue]) {
    for it in items {
        arr.object(|o| write_es_value_obj(o, it));
    }
}
