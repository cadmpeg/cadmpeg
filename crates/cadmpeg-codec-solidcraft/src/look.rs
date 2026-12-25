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
//! that material names. A hidden body is not visible. A look
//! of a whole component is retained without decoding.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, Identity, IdentityKey, MassPropertiesId};
use cadmpeg_ir::physics::{MassProperties, PhysicsTarget};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Body, Color};
use serde_json::{Map, Value};

use crate::loss::SolidcraftLossCode;

/// A document density is in g/cm³; the neutral unit is kg/mm³.
const KG_PER_MM3_PER_G_PER_CM3: f64 = 1.0e-6;

/// The identity of a record of `kind` keyed by `key`.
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

/// The colour of `look`: `color` as eight-bit red, green, and blue, and its
/// opacity, which is 1 where the look states none that is in `[0, 1]`.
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

/// The opacity that `look` states outside `[0, 1]`.
fn unread_opacity(look: &Value) -> Option<f64> {
    look.get("opacity")
        .and_then(Value::as_f64)
        .filter(|opacity| !(0.0..=1.0).contains(opacity))
}

/// The wire record of the appearance of `look`, with the identity key that
/// the same look always gets.
fn appearance(look: &Value) -> Option<(String, Value)> {
    let color = color(look)?;
    let name = look.get("name").and_then(Value::as_str);
    let mut properties = Map::new();
    if let Some(pbr) = look.get("pbr").and_then(Value::as_object) {
        for (key, value) in pbr {
            if value.is_f64() {
                properties.insert(key.clone(), value.clone());
            }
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
    Some((look.to_string(), record))
}

/// The appearances, bindings, and physical materials of one decode.
pub(crate) struct Looks<'a> {
    /// The document's appearances: bodies by name, and faces.
    appearances: Option<&'a Value>,
    /// The face looks of each body name, in document order.
    faces: BTreeMap<Option<&'a str>, Vec<&'a Value>>,
    /// The document's material of each body name.
    materials: Option<&'a Map<String, Value>>,
    /// The document's user materials.
    user_materials: &'a [Value],
    /// The names of the hidden bodies.
    hidden: BTreeSet<&'a str>,
    /// Whether the document records visibility.
    visibility: bool,
    /// The appearance records by identity.
    records: BTreeMap<String, Value>,
    /// The binding records.
    bindings: Vec<Value>,
    /// The material name of each body that has one.
    assigned: Vec<(BodyId, String)>,
    /// The recorded looks whose opacity is not in `[0, 1]`, by name.
    unread_opacities: BTreeSet<String>,
}

impl<'a> Looks<'a> {
    pub(crate) fn new(object: Option<&'a Map<String, Value>>) -> Self {
        let get = |key: &str| object.and_then(|object| object.get(key));
        let visibility = get("visibility");
        let appearances = get("appearances");
        let mut faces: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for look in appearances
            .and_then(|appearances| appearances.get("faces"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            faces
                .entry(look.get("body").and_then(Value::as_str))
                .or_default()
                .push(look);
        }
        Self {
            appearances,
            faces,
            materials: get("materials").and_then(Value::as_object),
            user_materials: get("user_materials")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice),
            hidden: visibility
                .and_then(|visibility| visibility.get("hidden_bodies"))
                .and_then(Value::as_array)
                .map(|names| names.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default(),
            visibility: visibility.is_some(),
            records: BTreeMap::new(),
            bindings: Vec::new(),
            assigned: Vec::new(),
            unread_opacities: BTreeSet::new(),
        }
    }

    /// The wire record of the appearance of `look`, noting an opacity that is
    /// not read.
    fn appearance(&mut self, look: &Value) -> Option<(String, Value)> {
        let appearance = appearance(look)?;
        if let Some(opacity) = unread_opacity(look) {
            let name = look.get("name").and_then(Value::as_str).unwrap_or("");
            self.unread_opacities
                .insert(format!("{name:?} ({opacity})"));
        }
        Some(appearance)
    }

    /// The identity of the appearance of `look`, recording it.
    fn record(&mut self, look: &Value) -> Option<String> {
        let (key, record) = self.appearance(look)?;
        let appearance_id = id("appearance", &key);
        let mut record = record;
        record["id"] = json!(appearance_id);
        self.records.entry(appearance_id.clone()).or_insert(record);
        Some(appearance_id)
    }

    /// The identity of the appearance of the material `name`.
    fn material(&mut self, name: &str) -> String {
        let appearance_id = id("appearance", &format!("material:{name}"));
        if !self.records.contains_key(&appearance_id) {
            let user = self
                .user_materials
                .iter()
                .find(|user| user.get("name").and_then(Value::as_str) == Some(name));
            let mut record = user
                .and_then(|user| user.get("appearance"))
                .and_then(|look| self.appearance(look))
                .map_or_else(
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

    /// Binds the looks of one body and of its faces, and sets whether it is
    /// visible. `faces` are the ids of its faces in face order and
    /// `face_names` their persistent names.
    pub(crate) fn body(&mut self, body: &mut Body, faces: &[String], face_names: &[String]) {
        let Some(name) = body.name.clone() else {
            return;
        };
        if self.visibility {
            body.visible = Some(!self.hidden.contains(name.as_str()));
        }
        let material = self
            .materials
            .and_then(|materials| materials.get(&name))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let look = self
            .appearances
            .and_then(|appearances| appearances.get("bodies")?.get(&name))
            .and_then(|look| self.record(look));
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
        for face in looks {
            let found = face
                .get("name")
                .and_then(Value::as_str)
                .and_then(|face_name| indices.get(face_name).copied())
                .and_then(|index| faces.get(index));
            let (Some(face_id), Some(appearance)) =
                (found, face.get("look").and_then(|look| self.record(look)))
            else {
                continue;
            };
            let target = json!({"kind": "face", "value": face_id});
            self.bind(&format!("face:{face_id}"), &target, &appearance, &json!({}));
        }
    }

    /// Adds the appearances, the bindings, and the physical materials of the
    /// user materials to `ir`, and returns the loss of the opacities that are
    /// not read.
    pub(crate) fn finish(
        mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
    ) -> Result<Option<LossNote>, CodecError> {
        // The schema names are this decoder's own, not the document's.
        for appearance_id in self.records.keys() {
            annotations.field_exactness(
                &Identity::new(appearance_id.clone()).map_err(malformed)?,
                "schema",
                cadmpeg_ir::Exactness::Inferred,
            )?;
        }
        let materials: BTreeSet<&str> = self
            .materials
            .into_iter()
            .flat_map(Map::values)
            .filter_map(Value::as_str)
            .collect();
        for user in self.user_materials {
            let Some(name) = user.get("name").and_then(Value::as_str) else {
                continue;
            };
            if materials.contains(name) {
                self.material(name);
            }
            let mut record = json!({"id": id("material", name), "name": name});
            if let Some(density) = user
                .get("density")
                .and_then(Value::as_f64)
                .filter(|density| *density > 0.0)
            {
                record["density"] = json!(density * KG_PER_MM3_PER_G_PER_CM3);
            }
            ir.model
                .physical_materials
                .push(cadmpeg_core::serde_erase::json::from_value(record).map_err(malformed)?);
        }
        let materials: BTreeMap<_, _> = ir
            .model
            .physical_materials
            .iter()
            .filter_map(|material| Some((material.name.as_deref()?, &material.id)))
            .collect();
        for (body, name) in &self.assigned {
            let Some(&material) = materials.get(name.as_str()) else {
                continue;
            };
            ctx.charge_entities(1, "solidcraft body material")?;
            let id = MassPropertiesId::compose(
                &cadmpeg_ir::identity_namespace!("solidcraft", "design", "mass-properties"),
                IdentityKey::encode_segment(body.as_str()),
            );
            let target = PhysicsTarget::Body { body: body.clone() };
            ir.model.mass_properties.push(MassProperties {
                material: Some(material.clone()),
                ..MassProperties::new(id, target.into())
            });
        }
        ctx.charge_entities(
            u64_from_index(self.records.len() + self.bindings.len()),
            "solidcraft looks",
        )?;
        for record in self.records.into_values() {
            ir.model
                .appearances
                .push(cadmpeg_core::serde_erase::json::from_value(record).map_err(malformed)?);
        }
        for binding in self.bindings {
            ir.model
                .appearance_bindings
                .push(cadmpeg_core::serde_erase::json::from_value(binding).map_err(malformed)?);
        }
        if self.unread_opacities.is_empty() {
            return Ok(None);
        }
        let looks: Vec<_> = self.unread_opacities.into_iter().collect();
        Ok(Some(SolidcraftLossCode::LookOpacityUnread.note(format!(
            "looks whose opacity is not in 0 to 1 are read as opaque: {}",
            looks.join(", ")
        ))))
    }
}
