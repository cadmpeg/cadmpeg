// SPDX-License-Identifier: Apache-2.0
//! Looks, materials, and visibility.
//!
//! A look is an appearance: its name, its colour and opacity, and its
//! physically based parameters. The document keeps one look for each body
//! name and one for each face, found by the face's persistent name. A look
//! binds to the bodies and faces it colours, once per distinct look. A body
//! that the document gives a material binds the material's name as the
//! `physical_material` channel; a user material is an appearance and a
//! physical material with its density, which the mass record of each body of
//! that material names. A hidden body is not visible. A look that names no
//! decoded body or face, and a look of a whole component, stay in the retained
//! section.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, Identity, IdentityKey, MassPropertiesId};
use cadmpeg_ir::physics::{
    MassProperties, PhysicalMaterial, PhysicsTarget, G_PER_CM3_TO_KG_PER_MM3,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Body, Color};
use serde_json::{Map, Value};

use crate::loss::SolidcraftLossCode;

fn id(kind: &'static str, key: &str) -> String {
    let namespace = match kind {
        "appearance" => cadmpeg_ir::identity_namespace!("solidcraft", "design", "appearance"),
        "binding" => {
            cadmpeg_ir::identity_namespace!("solidcraft", "design", "appearance-binding")
        }
        _ => cadmpeg_ir::identity_namespace!("solidcraft", "design", "physical-material"),
    };
    Identity::compose(&namespace, IdentityKey::encode_segment(key))
        .as_str()
        .to_owned()
}

fn malformed(error: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(format_args!("solidcraft look record: {error}"))
}

fn color(look: &Value) -> Option<Color> {
    let channels = look.get("color")?.as_array()?;
    let [r, g, b] = channels.as_slice() else {
        return None;
    };
    let channel = |value: &Value| Some(f64::from(u8::try_from(value.as_u64()?).ok()?) / 255.0);
    let opaque = Color::new(channel(r)?, channel(g)?, channel(b)?, 1.0)?;
    let stated = look.get("opacity").and_then(Value::as_f64);
    Some(
        stated
            .and_then(|opacity| opaque.with_alpha(opacity))
            .unwrap_or(opaque),
    )
}

fn unread_opacity(look: &Value) -> Option<&Value> {
    look.get("opacity").filter(|opacity| {
        !opacity.is_null()
            && !opacity
                .as_f64()
                .is_some_and(|opacity| (0.0..=1.0).contains(&opacity))
    })
}

/// The appearance record of a look, with the names of its fields that the
/// record does not state.
fn appearance(look: &Value) -> Option<(String, Value, Vec<&str>)> {
    let color = color(look)?;
    let name = look.get("name").and_then(Value::as_str);
    let mut properties = Map::new();
    let mut unread = Vec::new();
    for (key, value) in look.as_object()? {
        match (key.as_str(), value) {
            (_, Value::Null) | ("color" | "opacity", _) | ("name", Value::String(_)) => {}
            ("pbr", Value::Object(pbr)) => {
                for (key, value) in pbr {
                    match value.as_f64() {
                        Some(number) if !key.trim().is_empty() => {
                            properties.insert(key.clone(), json!(number));
                        }
                        _ if value.is_null() => {}
                        _ => unread.push(key.as_str()),
                    }
                }
            }
            (key, _) => unread.push(key),
        }
    }
    let mut record = json!({
        "base_color": {"r": color.r(), "g": color.g(), "b": color.b(), "a": color.a()},
        "properties": properties,
        "schema": "solidcraft look",
        "textures": [],
    });
    if let Some(name) = name {
        record["name"] = json!(name);
    }
    Some((look.to_string(), record, unread))
}

/// The looks of an `appearances` section, each as its path in the section.
fn paths(appearances: &Value) -> BTreeSet<String> {
    let Some(kinds) = appearances.as_object() else {
        return std::iter::once("appearances".to_owned())
            .filter(|_| !appearances.is_null())
            .collect();
    };
    let mut paths = BTreeSet::new();
    for (kind, looks) in kinds {
        match looks {
            Value::Null => {}
            Value::Object(looks) => {
                paths.extend(looks.keys().map(|name| format!("{kind}/{name}")));
            }
            Value::Array(looks) => {
                paths.extend((0..looks.len()).map(|index| format!("{kind}/{index}")));
            }
            _ => {
                paths.insert(kind.clone());
            }
        }
    }
    paths
}

fn name_of(material: &Value) -> Option<&str> {
    material.get("name").and_then(Value::as_str)
}

/// `items` in their stated order, grouped by section.
fn by_section(
    items: impl IntoIterator<Item = (&'static str, String)>,
) -> BTreeMap<&'static str, Vec<String>> {
    let mut sections = BTreeMap::<_, Vec<_>>::new();
    for (section, item) in items {
        sections.entry(section).or_default().push(item);
    }
    sections
}

pub(crate) struct Looks<'a> {
    appearances: Option<&'a Value>,
    faces: BTreeMap<Option<&'a str>, Vec<(usize, &'a Value)>>,
    materials: Option<&'a Map<String, Value>>,
    user_materials: &'a [Value],
    hidden: BTreeSet<&'a str>,
    visibility: bool,
    records: BTreeMap<String, Value>,
    bindings: Vec<Value>,
    assigned: Vec<(BodyId, String)>,
    /// The looks that no body or face has yet, by their path.
    unplaced: BTreeSet<String>,
    /// The opacities and fields of looks that do not read, each with the
    /// section that holds it.
    unread_opacities: BTreeSet<(&'static str, String)>,
    unread_fields: BTreeSet<(&'static str, String)>,
    unread_data: BTreeSet<String>,
    migrated_bodies: BTreeSet<String>,
    migrated_appearances: BTreeSet<String>,
    non_migrated_appearances: BTreeSet<String>,
}

impl<'a> Looks<'a> {
    pub(crate) fn new(object: Option<&'a Map<String, Value>>) -> Self {
        let get = |key: &str| object.and_then(|object| object.get(key));
        let visibility = get("visibility");
        let appearances = get("appearances");
        let mut faces: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (index, look) in appearances
            .and_then(|appearances| appearances.get("faces"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            faces
                .entry(look.get("body").and_then(Value::as_str))
                .or_default()
                .push((index, look));
        }
        let materials = get("materials").and_then(Value::as_object);
        let hidden: BTreeSet<&str> = visibility
            .and_then(|visibility| visibility.get("hidden_bodies"))
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mut unplaced = appearances.map(paths).unwrap_or_default();
        unplaced.extend(
            materials
                .into_iter()
                .flat_map(Map::keys)
                .map(|name| format!("materials/{name}")),
        );
        unplaced.extend(
            hidden
                .iter()
                .map(|name| format!("visibility/hidden_bodies/{name}")),
        );
        Self {
            appearances,
            faces,
            materials,
            user_materials: get("user_materials")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice),
            hidden,
            visibility: visibility.is_some(),
            records: BTreeMap::new(),
            bindings: Vec::new(),
            assigned: Vec::new(),
            unplaced,
            unread_opacities: BTreeSet::new(),
            unread_fields: BTreeSet::new(),
            unread_data: BTreeSet::new(),
            migrated_bodies: BTreeSet::new(),
            migrated_appearances: BTreeSet::new(),
            non_migrated_appearances: BTreeSet::new(),
        }
    }

    pub(crate) fn with_migrated_looks(mut self, names: &BTreeSet<String>) -> Self {
        self.migrated_bodies.clone_from(names);
        self
    }

    /// The record of `look`, which `section` holds.
    fn appearance(&mut self, section: &'static str, look: &Value) -> Option<(String, Value)> {
        let (key, record, unread) = appearance(look)?;
        let name = look.get("name").and_then(Value::as_str).unwrap_or("");
        if let Some(opacity) = unread_opacity(look) {
            self.unread_opacities
                .insert((section, format!("{name:?} ({opacity})")));
        }
        self.unread_fields.extend(
            unread
                .iter()
                .map(|field| (section, format!("{name:?} ({field})"))),
        );
        Some((key, record))
    }

    fn record_with_origin(&mut self, look: &Value, migrated: bool) -> Option<String> {
        let (key, record) = self.appearance("appearances", look)?;
        let appearance_id = id("appearance", &key);
        if migrated {
            self.migrated_appearances.insert(appearance_id.clone());
        } else {
            self.non_migrated_appearances.insert(appearance_id.clone());
        }
        let mut record = record;
        record["id"] = json!(appearance_id);
        self.records.entry(appearance_id.clone()).or_insert(record);
        Some(appearance_id)
    }

    fn record(&mut self, look: &Value) -> Option<String> {
        self.record_with_origin(look, false)
    }

    fn record_body(&mut self, name: &str, look: &Value) -> Option<String> {
        let migrated = self.migrated_bodies.contains(name);
        self.record_with_origin(look, migrated)
    }

    fn material(&mut self, name: &str) -> String {
        let appearance_id = id("appearance", &format!("material:{name}"));
        if !self.records.contains_key(&appearance_id) {
            let user = self
                .user_materials
                .iter()
                .find(|user| name_of(user) == Some(name));
            let look = user
                .and_then(|user| user.get("appearance"))
                .filter(|look| !look.is_null());
            let read = look.and_then(|look| self.appearance("user_materials", look));
            if look.is_some() && read.is_none() {
                self.unplaced.insert(format!("user_materials/{name}"));
            }
            let mut record = read.map_or_else(
                || json!({"properties": {}, "textures": []}),
                |(_, record)| record,
            );
            record["id"] = json!(appearance_id);
            record["name"] = json!(name);
            record["physical_token"] = json!(name);
            record["schema"] = json!("solidcraft material");
            self.records.insert(appearance_id.clone(), record);
        }
        appearance_id
    }

    fn bind(&mut self, key: &str, target: &Value, appearance: &str, channels: &Value) {
        self.bindings.push(json!({
            "id": id("binding", key),
            "target": {"entity": target},
            "appearance": appearance,
            "channels": channels,
        }));
    }

    fn bind_unresolved(
        &mut self,
        key: &str,
        source_entity_id: &str,
        appearance: &str,
        channels: &Value,
    ) {
        self.bindings.push(json!({
            "id": id("binding", key),
            "target": {"entity": {"kind": "unresolved"}},
            "source_entity_id": source_entity_id,
            "appearance": appearance,
            "channels": channels,
        }));
    }

    pub(crate) fn body(&mut self, body: &mut Body, faces: &[String], face_names: &[String]) {
        let name = body.name.clone();
        if self.visibility {
            let hidden = name
                .as_deref()
                .is_some_and(|name| self.hidden.contains(name));
            body.visible = Some(!hidden);
        }
        let Some(name) = name else {
            return;
        };
        self.unplaced
            .remove(&format!("visibility/hidden_bodies/{name}"));
        let material = self
            .materials
            .and_then(|materials| materials.get(&name))
            .and_then(Value::as_str)
            .map(str::to_owned);
        if material.is_some() {
            self.unplaced.remove(&format!("materials/{name}"));
        }
        let look = self
            .appearances
            .and_then(|appearances| appearances.get("bodies")?.get(&name))
            .and_then(|look| self.record_body(&name, look));
        if look.is_some() {
            self.unplaced.remove(&format!("bodies/{name}"));
        }
        if let Some(material) = &material {
            self.assigned.push((body.id.clone(), material.clone()));
        }
        let channels = material.as_ref().map_or_else(
            || json!({}),
            |material| json!({"physical_material": material}),
        );
        let appearance = match (look, &material) {
            (Some(look), _) => Some(look),
            (None, Some(material)) => Some(self.material(material)),
            (None, None) => None,
        };
        if let Some(appearance) = appearance {
            let target = json!({"kind": "body", "value": body.id});
            self.bind(
                &format!("body:{}", body.id),
                &target,
                &appearance,
                &channels,
            );
        }
        let Some(looks) = self.faces.get(&Some(name.as_str())).cloned() else {
            return;
        };
        let indices: BTreeMap<_, _> = face_names
            .iter()
            .enumerate()
            .rev()
            .map(|(i, n)| (n.as_str(), i))
            .collect();
        for (index, face) in looks {
            let found = face
                .get("name")
                .and_then(Value::as_str)
                .and_then(|face_name| indices.get(face_name).copied())
                .and_then(|face| faces.get(face));
            let (Some(face_id), Some(appearance)) =
                (found, face.get("look").and_then(|look| self.record(look)))
            else {
                continue;
            };
            let target = json!({"kind": "face", "value": face_id});
            self.bind(&format!("face:{face_id}"), &target, &appearance, &json!({}));
            self.unplaced.remove(&format!("faces/{index}"));
        }
    }

    /// Adds the looks and materials that `object` states to `ir`, where no
    /// body of the design is decoded, binding readable body looks as
    /// unresolved targets carrying `source_entity_id` while keeping them
    /// reported as unplaced.
    pub(crate) fn without_bodies(
        ctx: &DecodeContext<'_>,
        object: &'a Map<String, Value>,
        migrated_looks: &BTreeSet<String>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
    ) -> Result<Vec<(&'static str, LossNote)>, CodecError> {
        let mut looks = Self::new(Some(object)).with_migrated_looks(migrated_looks);
        if let Some(bodies) = object
            .get("appearances")
            .and_then(|appearances| appearances.get("bodies"))
            .and_then(Value::as_object)
        {
            for (name, look) in bodies {
                if name.trim().is_empty() {
                    continue;
                }
                let Some(appearance) = looks.record_body(name, look) else {
                    continue;
                };
                let channels = looks
                    .materials
                    .and_then(|materials| materials.get(name))
                    .and_then(Value::as_str)
                    .map_or_else(|| json!({}), |mat| json!({"physical_material": mat}));
                looks.bind_unresolved(
                    &format!("unresolved:body:{name}"),
                    name,
                    &appearance,
                    &channels,
                );
            }
        }
        looks.finish(ctx, ir, annotations)
    }

    /// Adds the design's own materials to `ir`.
    fn physical(&mut self, ir: &mut CadIr) -> Result<(), CodecError> {
        for user in self.user_materials {
            let Some(name) = name_of(user) else {
                continue;
            };
            let mut record = json!({"id": id("material", name), "name": name});
            if let Some(density) = user
                .get("density")
                .and_then(Value::as_f64)
                .filter(|density| *density > 0.0)
            {
                record["density"] = json!(density * G_PER_CM3_TO_KG_PER_MM3);
            }
            let mut material: PhysicalMaterial =
                cadmpeg_core::serde_erase::json::from_value(record).map_err(malformed)?;
            if let Some(card) = user.get("physical_card").filter(|card| !card.is_null()) {
                let (data, unread) = crate::materials::data(card);
                material.data = data.map(Box::new);
                self.unread_data
                    .extend(unread.into_iter().map(|part| format!("{name}/{part}")));
            }
            ir.model.physical_materials.push(material);
        }
        Ok(())
    }

    /// The looks and their fields that no neutral record states, each with the
    /// section that holds them.
    fn losses(self) -> Vec<(&'static str, LossNote)> {
        let unplaced = self.unplaced.into_iter().map(|path| {
            let section = match path.split_once('/') {
                Some(("materials", _)) => "materials",
                Some(("user_materials", _)) => "user_materials",
                Some(("visibility", _)) => "visibility",
                _ => "appearances",
            };
            (section, path)
        });
        let data = self.unread_data.into_iter();
        [
            (
                SolidcraftLossCode::LookOpacityUnread,
                by_section(self.unread_opacities),
                "looks whose opacity is not in 0 to 1 are read as opaque",
            ),
            (
                SolidcraftLossCode::LookUnplaced,
                by_section(unplaced),
                "looks that do not read, or that name no decoded body or face, stay in the \
                 retained section",
            ),
            (
                SolidcraftLossCode::LookParameterUnread,
                by_section(self.unread_fields),
                "look fields that are not numbers stay in the retained section",
            ),
            (
                SolidcraftLossCode::MaterialDataUndecoded,
                by_section(data.map(|part| ("user_materials", part))),
                "material data that does not read stays in the retained section",
            ),
        ]
        .into_iter()
        .flat_map(|(code, sections, text)| {
            sections.into_iter().map(move |(section, items)| {
                (section, code.note(format!("{text}: {}", items.join(", "))))
            })
        })
        .collect()
    }

    /// Adds the looks and materials to `ir`, and gives the losses with their
    /// sections.
    pub(crate) fn finish(
        mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
    ) -> Result<Vec<(&'static str, LossNote)>, CodecError> {
        for appearance_id in self.records.keys() {
            let identity = Identity::new(appearance_id.clone()).map_err(malformed)?;
            annotations.field_exactness(&identity, "schema", cadmpeg_ir::Exactness::Inferred)?;
            if self.migrated_appearances.contains(appearance_id)
                && !self.non_migrated_appearances.contains(appearance_id)
            {
                annotations.field_exactness(&identity, "name", cadmpeg_ir::Exactness::Inferred)?;
                annotations.field_exactness(
                    &identity,
                    "base_color",
                    cadmpeg_ir::Exactness::Inferred,
                )?;
            }
        }
        let materials: BTreeSet<&str> = self
            .materials
            .into_iter()
            .flat_map(Map::values)
            .filter_map(Value::as_str)
            .collect();
        for name in self.user_materials.iter().filter_map(name_of) {
            if materials.contains(name) {
                self.material(name);
            }
        }
        self.physical(ir)?;
        let mut materials: BTreeMap<_, _> = ir
            .model
            .physical_materials
            .iter()
            .filter_map(|material| Some((material.name.clone()?, material.id.clone())))
            .collect();
        for (body, name) in &self.assigned {
            let material = if let Some(existing) = materials.get(name.as_str()) {
                existing.clone()
            } else {
                let record = json!({"id": id("material", name), "name": name});
                let created: PhysicalMaterial =
                    cadmpeg_core::serde_erase::json::from_value(record).map_err(malformed)?;
                let mat_id = created.id.clone();
                ir.model.physical_materials.push(created);
                materials.insert(name.clone(), mat_id.clone());
                mat_id
            };
            ctx.charge_entities(1, "solidcraft body material")?;
            let id = MassPropertiesId::compose(
                &cadmpeg_ir::identity_namespace!("solidcraft", "design", "mass-properties"),
                IdentityKey::encode_segment(body.as_str()),
            );
            let target = PhysicsTarget::Body { body: body.clone() };
            ir.model.mass_properties.push(MassProperties {
                material: Some(material),
                ..MassProperties::new(id, target.into())
            });
        }
        let look_count = u64_from_index(self.records.len())
            .checked_add(u64_from_index(self.bindings.len()))
            .ok_or_else(|| malformed("solidcraft look count overflow"))?;
        ctx.charge_entities(look_count, "solidcraft looks")?;
        for record in std::mem::take(&mut self.records).into_values() {
            ir.model
                .appearances
                .push(cadmpeg_core::serde_erase::json::from_value(record).map_err(malformed)?);
        }
        for binding in std::mem::take(&mut self.bindings) {
            ir.model
                .appearance_bindings
                .push(cadmpeg_core::serde_erase::json::from_value(binding).map_err(malformed)?);
        }
        Ok(self.losses())
    }
}

#[cfg(test)]
mod tests {
    use super::Looks;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::CadIr;

    #[test]
    fn assigned_builtin_material_emits_physical_material_and_mass_link() {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("ctx");
        let mut ir = CadIr::empty();
        let body_id = cadmpeg_ir::ids::BodyId::mint("solidcraft:model:body#0").expect("body id");
        let mut looks = Looks::new(None);
        looks.assigned.push((body_id.clone(), "Steel".to_owned()));
        let mut annotations = AnnotationBuilder::new();
        looks
            .finish(&ctx, &mut ir, &mut annotations)
            .expect("finish");
        ctx.finish_session().expect("done");
        assert_eq!(ir.model.physical_materials.len(), 1);
        let mat = &ir.model.physical_materials[0];
        assert_eq!(mat.name.as_deref(), Some("Steel"));
        assert!(mat.density.is_none());
        assert_eq!(ir.model.mass_properties.len(), 1);
        assert_eq!(ir.model.mass_properties[0].material.as_ref(), Some(&mat.id));
    }
}
