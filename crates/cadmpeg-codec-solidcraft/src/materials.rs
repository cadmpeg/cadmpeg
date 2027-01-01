// SPDX-License-Identifier: Apache-2.0
//! The engineering data card of a user material.
//!
//! A card and a neutral record name the same values. [`KINDS`] holds the names
//! that differ, so one table reads and writes them.

use std::collections::BTreeSet;

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::physics::material_data::{MaterialData, MaterialFamily, MaterialProperty};
use cadmpeg_ir::physics::CUBIC_MM_PER_CUBIC_M;
use serde_json::{Map, Value};

const MM_PER_M: f64 = cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();

/// A field name of a card with its neutral name.
type Field = (&'static str, &'static str);

/// Each property kind of a card, its neutral kind, its fields, and the first
/// card version that holds it.
const KINDS: &[(&str, &str, &[Field], u32)] = &[
    ("density", "density", &[("kg_m3", "density")], 1),
    ("elasticity", "elasticity", &[("model", "model")], 1),
    ("tensile_strength", "tensile_strength", PRESSURE, 1),
    ("compressive_strength", "compressive_strength", PRESSURE, 1),
    ("yield_strength", "yield_strength", PRESSURE, 1),
    ("shear_strength", "shear_strength", PRESSURE, 1),
    (
        "thermal_conductivity",
        "thermal_conductivity",
        &[("w_m_k", "conductivity"), ("axes", "axes")],
        1,
    ),
    (
        "thermal_expansion",
        "thermal_expansion",
        &[("per_k", "expansion"), ("axes", "axes")],
        1,
    ),
    ("specific_heat", "specific_heat", &[("j_kg_k", "heat")], 1),
    (
        "elongation_break",
        "break_elongation",
        &[("ratio", "strain")],
        2,
    ),
    ("proof_stress", "proof_stress", PRESSURE, 2),
    (
        "hardness",
        "hardness",
        &[("scale", "scale"), ("value", "number")],
        2,
    ),
    (
        "heat_deflection",
        "heat_deflection",
        &[("k", "temperature"), ("load_pa", "load")],
        2,
    ),
    ("flexural_strength", "flexural_strength", PRESSURE, 2),
    ("flexural_modulus", "flexural_modulus", PRESSURE, 2),
    ("tensile_modulus", "tensile_modulus", PRESSURE, 2),
    (
        "compressive_yield_strength",
        "compressive_yield_strength",
        PRESSURE,
        3,
    ),
    (
        "bearing_ultimate_strength",
        "bearing_ultimate_strength",
        BEARING,
        3,
    ),
    (
        "bearing_yield_strength",
        "bearing_yield_strength",
        BEARING,
        3,
    ),
    ("compression_modulus", "compression_modulus", PRESSURE, 3),
    ("shear_modulus", "shear_modulus", PRESSURE, 3),
];

const PRESSURE: &[Field] = &[("pa", "pressure")];
const BEARING: &[Field] = &[
    ("pa", "pressure"),
    ("edge_distance_ratio", "edge_distance_ratio"),
];
const MODEL: &[Field] = &[
    ("symmetry", "kind"),
    ("axes", "axes"),
    ("young_modulus_pa", "young_modulus"),
    ("poisson_ratio", "poisson_ratio"),
    ("young_moduli_pa", "young_moduli"),
    ("shear_moduli_pa", "shear_moduli"),
    ("poisson_ratios", "poisson_ratios"),
];
const CONDITIONS: &[Field] = &[
    ("temperature_k", "temperature"),
    ("moisture_dry_basis_kg_kg", "moisture"),
    ("strain_rate_per_s", "strain_rate"),
    ("state", "state"),
    ("direction", "direction"),
    ("method", "method"),
    ("product_form", "product_form"),
];
const THICKNESS: [&str; 2] = ["thickness_min_m", "thickness_max_m"];
const AXES: &[Field] = &[("material123", "principal"), ("wood_lrt", "wood_grain")];

/// The kinds that a card holds once.
const SINGLE: &[&str] = &[
    "density",
    "elasticity",
    "thermal_conductivity",
    "thermal_expansion",
    "specific_heat",
];
const MOST_PROPERTIES_BEFORE_VERSION_3: usize = 32;

#[derive(Clone, Copy)]
enum Toward {
    Neutral,
    Card,
}

impl Toward {
    fn names(self, (card, neutral): Field) -> (&'static str, &'static str) {
        match self {
            Self::Neutral => (card, neutral),
            Self::Card => (neutral, card),
        }
    }
}

/// `record` under the other names of `fields`. `None` where it states a field
/// that `fields` does not hold.
fn renamed(record: &Value, fields: &[Field], toward: Toward) -> Option<Value> {
    let mut out = Map::new();
    for (key, value) in record.as_object()? {
        if value.is_null() {
            continue;
        }
        let (_, to) = fields
            .iter()
            .map(|field| toward.names(*field))
            .find(|(from, _)| from == key)?;
        let value = match key.as_str() {
            "axes" => {
                let (_, axes) = AXES
                    .iter()
                    .map(|axes| toward.names(*axes))
                    .find(|(from, _)| value == from)?;
                json!(axes)
            }
            "model" => renamed(value, MODEL, toward)?,
            _ => value.clone(),
        };
        out.insert(to.to_owned(), value);
    }
    Some(Value::Object(out))
}

/// A value scaled by a power of ten, by the operation that keeps its digits.
fn scaled(value: &Value, by: impl Fn(f64) -> f64) -> Option<Value> {
    Some(json!(by(value.as_f64()?)))
}

fn property(record: &Value) -> Option<MaterialProperty> {
    let object = record.as_object()?;
    if object
        .keys()
        .any(|key| !["data", "source_id", "conditions", "basis"].contains(&key.as_str()))
    {
        return None;
    }
    let mut data = record.get("data")?.clone();
    let kind = data.as_object_mut()?.remove("kind")?;
    let (_, neutral, fields, _) = KINDS.iter().find(|(card, ..)| kind == *card)?;
    let mut value = renamed(&data, fields, Toward::Neutral)?;
    if *neutral == "density" {
        value["density"] = scaled(&value["density"], |density| density / CUBIC_MM_PER_CUBIC_M)?;
    }
    value["kind"] = json!(neutral);
    let mut stated = record.get("conditions").cloned().unwrap_or(json!({}));
    let stated_object = stated.as_object_mut()?;
    let mut thickness = [Value::Null, Value::Null];
    for (key, bound) in THICKNESS.into_iter().zip(&mut thickness) {
        if let Some(value) = stated_object.remove(key).filter(|value| !value.is_null()) {
            *bound = scaled(&value, |value| value * MM_PER_M)?;
        }
    }
    let mut conditions = renamed(&stated, CONDITIONS, Toward::Neutral)?;
    conditions["thickness"] = json!(thickness);
    let mut wire = json!({"value": value, "conditions": conditions});
    for (from, to) in [("source_id", "source"), ("basis", "basis")] {
        if let Some(value) = record.get(from).filter(|value| !value.is_null()) {
            wire[to] = value.clone();
        }
    }
    json::from_value(wire).ok()
}

/// The data of `card`, and what of it has no neutral form.
pub(crate) fn data(card: &Value) -> (Option<MaterialData>, Vec<String>) {
    let mut unread = Vec::new();
    let mut data = MaterialData::default();
    let Some(object) = card.as_object() else {
        return (None, vec!["the card".to_owned()]);
    };
    let texts = |value: &Value| -> Option<Vec<String>> { json::from_value(value.clone()).ok() };
    for (key, value) in object {
        let text = || value.as_str().map(str::to_owned);
        let read = match key.as_str() {
            _ if value.is_null() => true,
            "schema_version" => value.is_u64(),
            "designation" => {
                data.designation = text();
                data.designation.is_some()
            }
            "description" => {
                data.description = text();
                data.description.is_some()
            }
            "family" => {
                data.family = json::from_value(value.clone()).ok();
                data.family.is_some()
            }
            "designations" => texts(value)
                .map(|texts| data.other_designations = texts)
                .is_some(),
            "similar_to" => texts(value).map(|texts| data.similar_to = texts).is_some(),
            "sources" | "properties" => value.is_array(),
            _ => false,
        };
        if !read {
            unread.push(key.clone());
        }
    }
    let items = |key: &str| {
        card.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    for source in items("sources") {
        let mut record = source.clone();
        if let Some(record) = record.as_object_mut() {
            if let Some(id) = record.remove("id") {
                record.insert("key".to_owned(), id);
            }
            record.retain(|_, value| !value.is_null());
        }
        match json::from_value(record) {
            Ok(source) => data.sources.push(source),
            Err(_) => unread.push(format!("source {}", source["id"])),
        }
    }
    for record in items("properties") {
        match property(record) {
            Some(property) => data.properties.push(property),
            None => unread.push(format!("property {}", record["data"]["kind"])),
        }
    }
    (Some(data), unread)
}

/// The card of the data of the material `name`, and what of it no card holds.
pub(crate) fn card(data: &MaterialData, name: &str) -> (Value, Vec<String>) {
    let mut unwritten = Vec::new();
    let mut version = 1;
    let mut sources = Vec::new();
    let mut keys = BTreeSet::new();
    for source in &data.sources {
        let Some(kind) = source.kind else {
            unwritten.push(format!("source {} without a kind", source.key));
            continue;
        };
        if !keys.insert(source.key.as_str()) {
            unwritten.push(format!("repeated source {}", source.key));
            continue;
        }
        sources.push(json!({
            "id": source.key, "title": source.title.as_deref().unwrap_or(&source.key),
            "kind": kind, "license": source.license, "reference": source.reference,
        }));
    }
    let mut properties = Vec::new();
    let mut labels = BTreeSet::new();
    for property in &data.properties {
        let written = json::to_value(property)
            .ok()
            .and_then(|wire| card_property(&wire));
        let kind = |wire: &Value| wire["data"]["kind"].as_str().unwrap_or_default().to_owned();
        let Some((record, needs)) = written.filter(|(record, _)| {
            record["source_id"]
                .as_str()
                .is_some_and(|source| keys.contains(source))
        }) else {
            unwritten.push(format!("property {}", describe(property)));
            continue;
        };
        let label = if SINGLE.contains(&kind(&record).as_str()) {
            kind(&record)
        } else {
            let data = &record["data"];
            let conditions = &record["conditions"];
            [
                &data["kind"],
                &data["scale"],
                &data["load_pa"],
                &data["edge_distance_ratio"],
                &conditions["direction"],
                &record["basis"],
            ]
            .map(Value::to_string)
            .join(":")
        };
        if !labels.insert(label) {
            unwritten.push(format!("repeated property {}", describe(property)));
            continue;
        }
        version = version.max(needs);
        properties.push(record);
    }
    if properties.len() > MOST_PROPERTIES_BEFORE_VERSION_3 {
        version = 3;
    }
    let mut card = json!({
        "designation": data.designation.as_deref().unwrap_or(name),
        "family": data.family.unwrap_or(MaterialFamily::Other),
        "sources": sources, "properties": properties,
    });
    if let Some(description) = &data.description {
        card["description"] = json!(description);
    }
    for (key, texts) in [
        ("designations", &data.other_designations),
        ("similar_to", &data.similar_to),
    ] {
        if !texts.is_empty() {
            card[key] = json!(texts);
        }
    }
    if ["description", "designations", "similar_to"]
        .iter()
        .any(|key| card.get(key).is_some())
    {
        version = version.max(2);
    }
    card["schema_version"] = json!(version);
    (card, unwritten)
}

fn describe(property: &MaterialProperty) -> String {
    json::to_value(&property.value)
        .ok()
        .and_then(|value| Some(value.get("kind")?.as_str()?.to_owned()))
        .unwrap_or_default()
}

/// The card record of a neutral property, and the first card version that
/// holds it.
fn card_property(wire: &Value) -> Option<(Value, u32)> {
    let mut value = wire.get("value")?.clone();
    let kind = value.as_object_mut()?.remove("kind")?;
    let (card, neutral, fields, mut version) =
        *KINDS.iter().find(|(_, neutral, ..)| kind == *neutral)?;
    if neutral == "density" {
        value["density"] = scaled(&value["density"], |density| density * CUBIC_MM_PER_CUBIC_M)?;
    }
    let mut data = renamed(&value, fields, Toward::Card)?;
    if fields.len() == BEARING.len() && fields[1].0 == BEARING[1].0 {
        data.get("edge_distance_ratio")?;
    }
    data["kind"] = json!(card);
    let mut stated = wire.get("conditions")?.clone();
    let thickness = stated.as_object_mut()?.remove("thickness")?;
    let mut conditions = renamed(&stated, CONDITIONS, Toward::Card)?;
    for (index, key) in THICKNESS.into_iter().enumerate() {
        if let Some(bound) = thickness.get(index).filter(|bound| !bound.is_null()) {
            conditions[key] = scaled(bound, |bound| bound / MM_PER_M)?;
            version = 3;
        }
    }
    let has = |key: &str| conditions.get(key).is_some();
    if has("product_form")
        || conditions
            .get("direction")
            .and_then(Value::as_str)
            .is_some_and(|direction| direction.ends_with("_transverse"))
    {
        version = 3;
    }
    if has("direction") || has("method") || wire.get("basis").is_some() {
        version = version.max(2);
    }
    let mut record = json!({
        "data": data, "conditions": conditions, "source_id": wire.get("source")?,
    });
    if let Some(basis) = wire.get("basis") {
        record["basis"] = basis.clone();
    }
    Some((record, version))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::json;
    use cadmpeg_ir::physics::material_data::MaterialValue;
    use serde_json::Value;

    use super::{card, data, KINDS};

    fn sample(kind: &str) -> Value {
        let mut data = match kind {
            "density" => json!({"kg_m3": 2700.0}),
            "elasticity" => json!({"model": {
                "symmetry": "orthotropic", "axes": "wood_lrt",
                "young_moduli_pa": [1.0e10, 1.0e9, 5.0e8],
                "shear_moduli_pa": [7.0e8, 6.0e7, 6.5e8],
                "poisson_ratios": [0.3, 0.4, 0.02],
            }}),
            "thermal_conductivity" => json!({"w_m_k": [0.3, 0.2, 0.1], "axes": "wood_lrt"}),
            "thermal_expansion" => json!({"per_k": [1.0e-5, -1.0e-6, 0.0], "axes": "material123"}),
            "specific_heat" => json!({"j_kg_k": 900.0}),
            "elongation_break" => json!({"ratio": 0.12}),
            "hardness" => json!({"scale": "shore_a", "value": 60.0}),
            "heat_deflection" => json!({"k": 370.0, "load_pa": 1.8e6}),
            "bearing_ultimate_strength" | "bearing_yield_strength" => {
                json!({"pa": 6.0e8, "edge_distance_ratio": 1.5})
            }
            _ => json!({"pa": 3.0e8}),
        };
        data["kind"] = json!(kind);
        data
    }

    fn full_card() -> Value {
        let properties: Vec<Value> = KINDS
            .iter()
            .map(|(kind, ..)| {
                json!({
                    "data": sample(kind), "source_id": "s1",
                    "conditions": {
                        "temperature_k": 293.0, "state": "T6", "method": "tensile test",
                        "product_form": "hand_forging",
                        "thickness_min_m": 0.001, "thickness_max_m": 0.05,
                    },
                    "basis": "a_basis",
                })
            })
            .collect();
        json!({
            "schema_version": 3, "designation": "Alloy", "family": "metal",
            "description": "A test alloy", "designations": ["A1"], "similar_to": ["B2"],
            "sources": [{
                "id": "s1", "title": "Handbook", "kind": "public_reference",
                "license": null, "reference": "p. 3",
            }],
            "properties": properties,
        })
    }

    #[test]
    fn every_property_kind_is_written_as_it_is_read() {
        let stated = full_card();
        let (read, unread) = data(&stated);
        let read = read.unwrap();
        assert_eq!(unread, Vec::<String>::new());
        assert_eq!(read.properties.len(), 21);
        assert!(matches!(
            read.properties[0].value,
            MaterialValue::Density { density } if (density.get() - 2.7e-6).abs() < 1.0e-18
        ));
        let (written, unwritten) = card(&read, "Alloy");
        assert_eq!(unwritten, Vec::<String>::new());
        assert_eq!(written, stated);
    }

    #[test]
    fn a_card_takes_the_first_version_that_holds_it() {
        let versions: Vec<_> = [("yield_strength", 1), ("hardness", 2), ("shear_modulus", 3)]
            .into_iter()
            .map(|(kind, version)| {
                let stated = json!({
                    "schema_version": version, "designation": "M", "family": "other",
                    "sources": [{
                        "id": "s", "title": "s", "kind": "measurement",
                        "license": null, "reference": null,
                    }],
                    "properties": [{"data": sample(kind), "source_id": "s", "conditions": {}}],
                });
                assert_eq!(card(&data(&stated).0.unwrap(), "M").0, stated);
                version
            })
            .collect();
        assert_eq!(versions, [1, 2, 3]);
    }

    #[test]
    fn a_property_without_a_card_form_is_named() {
        let mut stated = full_card();
        stated["properties"][0]["data"]["future"] = json!(1);
        let (read, unread) = data(&stated);
        assert_eq!(unread, ["property \"density\""]);
        let mut read = read.unwrap();
        read.properties[0].source = None;
        assert_eq!(card(&read, "Alloy").1, ["property elasticity"]);
    }
}
