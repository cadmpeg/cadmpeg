// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde_json::Value;

use super::{rows, Mapping};

pub(super) fn decode(value: &Value, depth: usize) -> Mapping<Value> {
    if depth > 100 {
        return Err("snapshot nesting exceeds the limit".into());
    }
    let inner = value.get("value").ok_or("typed value is missing")?;
    match value.get("typeName").and_then(Value::as_str) {
        Some("Map") => {
            let mut result = serde_json::Map::new();
            for entry in inner
                .as_array()
                .filter(|v| v.len() <= crate::archive::ROWS)
                .ok_or("typed map is invalid")?
            {
                let next_depth = depth
                    .checked_add(1)
                    .ok_or("snapshot nesting depth overflow")?;
                let key = decode(entry.get("key").ok_or("map key is missing")?, next_depth)?;
                let key = key.as_str().ok_or("map key is not text")?;
                let value = decode(
                    entry.get("value").ok_or("map value is missing")?,
                    next_depth,
                )?;
                if result.insert(key.to_owned(), value).is_some() {
                    return Err("map key repeats".into());
                }
            }
            Ok(Value::Object(result))
        }
        Some("Array") => {
            let next_depth = depth
                .checked_add(1)
                .ok_or("snapshot nesting depth overflow")?;
            inner
                .as_array()
                .filter(|v| v.len() <= crate::archive::ROWS)
                .ok_or("typed array is invalid")?
                .iter()
                .map(|v| decode(v, next_depth))
                .collect()
        }
        Some(_) => Ok(inner.clone()),
        None => Err("typed value has no type".into()),
    }
}

pub(super) fn read(response: &Value) -> Mapping<Value> {
    let snapshot = decode(
        response.get("result").ok_or("snapshot result is missing")?,
        0,
    )?;
    if snapshot.get("schemaVersion").and_then(Value::as_f64) != Some(1.0) {
        return Err("snapshot schema is unsupported".into());
    }
    rows(&snapshot, "entityIds")?;
    for entity in rows(&snapshot, "entities")? {
        super::text(entity, "entityType")?;
        for id in rows(entity, "ids")? {
            if id.as_str().is_none() {
                return Err("entity identity is not text".into());
            }
        }
    }
    if creations(&snapshot).is_none() {
        return Err("snapshot featureCreations is not a map".into());
    }
    for key in ["variables", "sketchPlanes"] {
        if !snapshot.get(key).is_some_and(Value::is_object) {
            return Err(format!("snapshot {key} is not a map"));
        }
    }
    Ok(snapshot)
}

pub(super) fn creations(snapshot: &Value) -> Option<&serde_json::Map<String, Value>> {
    ["featureCreations", "createdBy"]
        .into_iter()
        .find_map(|key| snapshot.get(key))
        .and_then(Value::as_object)
}

pub(super) fn topology(snapshot: &Value) -> Mapping<Value> {
    let mut bodies = Vec::new();
    let mut faces = Vec::new();
    let mut edges = Vec::new();
    let mut vertices = Vec::new();
    for entity in rows(snapshot, "entities")? {
        for id in rows(entity, "ids")? {
            let mut record = entity.clone();
            record["id"] = id.clone();
            match super::text(entity, "entityType")? {
                "BODY" => bodies.push(record),
                "FACE" => {
                    record["loops"] = Value::Array(Vec::new());
                    faces.push(record);
                }
                "EDGE" => edges.push(record),
                "VERTEX" => vertices.push(record),
                _ => return Err("snapshot entity type is unsupported".into()),
            }
        }
    }
    if let Some(body) = bodies.first_mut() {
        body["faces"] = Value::Array(faces);
        body["edges"] = Value::Array(edges);
        body["vertices"] = Value::Array(vertices);
    } else if !faces.is_empty() || !edges.is_empty() || !vertices.is_empty() {
        return Err("snapshot topology has no body".into());
    }
    Ok(cadmpeg_core::json!({"bodies": bodies}))
}
