// SPDX-License-Identifier: Apache-2.0
//! Document metadata, options, shadow settings, attribute dictionaries, and
//! bounded JSON serialization for nested `AttrValue::Array` values.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, UnitSystem};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::scalar::FiniteReal;

use super::{bump, non_empty, resolve_length_symbol, StructureConverter};
use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{
    format_guid_uuid, AttrDict, AttrValue, OptionsProvider, ShadowInfo, SkpModel, Span, MM_PER_INCH,
};

// resource-cap: MAX_ATTR_ARRAY_DEPTH = 2
const MAX_ATTR_ARRAY_DEPTH: usize = 32;
// resource-cap: MAX_ATTR_JSON_BYTES = 2
const MAX_ATTR_JSON_BYTES: usize = 64 * 1024;
// resource-cap: MAX_ATTR_JSON_NODES = 4
const MAX_ATTR_JSON_NODES: usize = 8192;

impl StructureConverter<'_, '_> {
    pub(super) fn emit_document_data(&mut self) -> Result<(), CodecError> {
        let (length_symbol, declared) = resolve_length_symbol(self.model);
        if let Some(symbol) = length_symbol {
            let mut system = UnitSystem::new(symbol);
            system.angle = Some(UnitSymbol::Deg);
            self.ir.model.product_definitions[self.root_idx].units = Some(system);
        } else if declared {
            self.losses.push(
                SkpLossCode::UnknownLengthUnit.note(
                    "model declares a length unit code or name outside supported unit symbols",
                ),
            );
        }

        if let Some(title) = self.model.metadata.name.as_deref().and_then(non_empty) {
            self.ir.model.product_definitions[self.root_idx].title = Some(title);
        }
        if let Some(desc) = self
            .model
            .metadata
            .description
            .as_deref()
            .and_then(non_empty)
        {
            self.ir.model.product_definitions[self.root_idx].description = Some(desc);
        }

        // Emit ModelProperties fallback title/description and document-level dicts.
        self.apply_model_properties_title_desc(self.model.model_attr_dicts);
        if let Some(root_def) = self.model.definitions.first() {
            self.apply_model_properties_title_desc(root_def.attr_dicts);
        }
        if let Some(guid) = self
            .model
            .metadata
            .guid
            .or_else(|| self.model.definitions.first().and_then(|d| d.guid))
        {
            self.push_typed_attr(
                "doc",
                0,
                AttributeTarget::Document,
                "skp.guid",
                vec![Some(AttributeValue::String(format_guid_uuid(guid)))],
            )?;
        }
        if let Some(active) = self.model.active_layer {
            if let Some(layer) = self.model.layers.get(active.index()) {
                self.push_typed_attr(
                    "doc",
                    0,
                    AttributeTarget::Document,
                    "skp.active_layer",
                    vec![Some(AttributeValue::String(layer.name.clone()))],
                )?;
            }
        }
        if let Some(provider) = self.model.options_provider("UnitsOptions") {
            self.emit_units_options(provider)?;
        }
        if let Some(shadows) = &self.model.shadows {
            self.emit_shadow_info(shadows)?;
        }
        if !self.model.classification_schemas.is_empty() {
            let names: Vec<Option<AttributeValue>> = self
                .model
                .classification_schemas
                .iter()
                .filter_map(|schema| non_empty(&schema.name))
                .map(|name| Some(AttributeValue::String(name)))
                .collect();
            if !names.is_empty() {
                self.push_typed_attr(
                    "doc",
                    0,
                    AttributeTarget::Document,
                    "skp.classification_schemas",
                    names,
                )?;
            }
            let dir_paths: Vec<Option<AttributeValue>> = self
                .model
                .classification_schemas
                .iter()
                .map(|schema| {
                    schema
                        .dir_path
                        .as_deref()
                        .and_then(non_empty)
                        .map(AttributeValue::String)
                })
                .collect();
            if dir_paths.iter().any(Option::is_some) {
                self.push_typed_attr(
                    "doc",
                    0,
                    AttributeTarget::Document,
                    "skp.classification_schema_paths",
                    dir_paths,
                )?;
            }
        }
        self.emit_dicts(
            "model",
            0,
            &AttributeTarget::Document,
            self.model.model_attr_dicts,
        )?;
        if let Some(root_def) = self.model.definitions.first() {
            self.emit_dicts("model", 0, &AttributeTarget::Document, root_def.attr_dicts)?;
        }
        Ok(())
    }

    fn apply_model_properties_title_desc(&mut self, span: Span) {
        for dict in self.model.dicts(span) {
            if dict.name != "ModelProperties" {
                continue;
            }
            for entry in self.model.dict_entries(dict) {
                if let AttrValue::String(text) = &entry.value {
                    if text.trim().is_empty() {
                        continue;
                    }
                    let root = &mut self.ir.model.product_definitions[self.root_idx];
                    if entry.key == "Name" && root.title.is_none() {
                        root.title = Some(text.clone());
                    } else if entry.key == "Description" && root.description.is_none() {
                        root.description = Some(text.clone());
                    }
                }
            }
        }
    }

    fn emit_units_options(&mut self, provider: &OptionsProvider) -> Result<(), CodecError> {
        for (key, value) in &provider.entries {
            let attr_name = format!("skp.units.{}", snake_key(key));
            let values = match (key.as_str(), value) {
                ("LengthSnapLength", AttrValue::Float64(inches) | AttrValue::Length(inches)) => {
                    match AttributeValue::quantity(inches * MM_PER_INCH, Quantity::LENGTH) {
                        Some(v) => vec![Some(v)],
                        None => {
                            bump(&mut self.nonfinite_attr_count);
                            continue;
                        }
                    }
                }
                ("SnapAngle", AttrValue::Float64(deg)) => {
                    match AttributeValue::quantity(
                        deg * cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0,
                        Quantity::ANGLE,
                    ) {
                        Some(v) => vec![Some(v)],
                        None => {
                            bump(&mut self.nonfinite_attr_count);
                            continue;
                        }
                    }
                }
                _ => self.convert_attr_value(value)?,
            };
            self.push_typed_attr("doc", 0, AttributeTarget::Document, &attr_name, values)?;
        }
        Ok(())
    }

    fn emit_shadow_info(&mut self, shadows: &ShadowInfo) -> Result<(), CodecError> {
        let target = AttributeTarget::Document;
        if let Some(city) = shadows.city.as_deref().and_then(non_empty) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.city",
                vec![Some(AttributeValue::String(city))],
            )?;
        }
        if let Some(country) = shadows.country.as_deref().and_then(non_empty) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.country",
                vec![Some(AttributeValue::String(country))],
            )?;
        }
        if let Some(lat) = shadows.latitude.and_then(FiniteReal::new) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.latitude_deg",
                vec![Some(AttributeValue::Float(lat))],
            )?;
        }
        if let Some(lon) = shadows.longitude.and_then(FiniteReal::new) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.longitude_deg",
                vec![Some(AttributeValue::Float(lon))],
            )?;
        }
        if let Some(tz) = shadows.tz_offset_hours.and_then(FiniteReal::new) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.tz_offset_hours",
                vec![Some(AttributeValue::Float(tz))],
            )?;
        }
        if let Some(nv) = shadows.north_vector {
            if let Some(vec_val) = AttributeValue::vector(nv) {
                self.push_typed_attr(
                    "doc",
                    0,
                    target.clone(),
                    "skp.location.north_vector",
                    vec![Some(vec_val)],
                )?;
            }
        }
        let north_angle = shadows.north_angle_deg.or_else(|| {
            let [vx, vy, _] = shadows.north_vector?;
            (vx.is_finite() && vy.is_finite() && (vx != 0.0 || vy != 0.0)).then(|| {
                let deg = libm::atan2(vx, vy).to_degrees();
                if deg < 0.0 {
                    deg + 360.0
                } else {
                    deg
                }
            })
        });
        if let Some(angle) = north_angle.and_then(FiniteReal::new) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.north_angle_deg",
                vec![Some(AttributeValue::Float(angle))],
            )?;
        }
        if let Some(t) = shadows.shadow_time {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.shadow.time",
                vec![Some(AttributeValue::Integer(i64::from(t)))],
            )?;
        }
        for (name, flag) in [
            ("skp.shadow.daylight_savings", shadows.daylight_savings),
            ("skp.shadow.display_shadows", shadows.display_shadows),
            ("skp.shadow.display_north", shadows.display_north),
            (
                "skp.shadow.display_on_all_faces",
                shadows.display_on_all_faces,
            ),
            (
                "skp.shadow.display_on_ground_plane",
                shadows.display_on_ground_plane,
            ),
            ("skp.shadow.edges_cast_shadows", shadows.edges_cast_shadows),
            (
                "skp.shadow.use_sun_for_all_shading",
                shadows.use_sun_for_all_shading,
            ),
        ] {
            if let Some(value) = flag {
                self.push_typed_attr(
                    "doc",
                    0,
                    target.clone(),
                    name,
                    vec![Some(AttributeValue::Boolean(value))],
                )?;
            }
        }
        if let Some(light) = shadows.light {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.shadow.light",
                vec![Some(AttributeValue::Integer(i64::from(light)))],
            )?;
        }
        if let Some(dark) = shadows.dark {
            self.push_typed_attr(
                "doc",
                0,
                target,
                "skp.shadow.dark",
                vec![Some(AttributeValue::Integer(i64::from(dark)))],
            )?;
        }
        Ok(())
    }

    pub(super) fn emit_entity_attributes(&mut self) -> Result<(), CodecError> {
        for (raw_def, def) in self.model.definitions.iter().enumerate() {
            let Some(def_key) = self.def_key_by_idx[raw_def] else {
                continue;
            };
            for face in &def.faces {
                let fid = ids::face_id(def_key, face.entity_id);
                if self.existing_faces.contains(fid.as_str()) {
                    if let Some(layer_idx) = face.layer.or(self.untagged_layer) {
                        if let Some(layer_id) = self
                            .tag_layer_ids
                            .get(layer_idx.index())
                            .and_then(Option::as_ref)
                        {
                            self.layer_items
                                .entry(layer_id.clone())
                                .or_default()
                                .push(PresentationItem::Face { face: fid.clone() });
                        }
                    }
                    self.emit_dicts(
                        "face",
                        face.entity_id,
                        &AttributeTarget::Face(fid),
                        face.attr_dicts,
                    )?;
                } else if !face.attr_dicts.is_empty() {
                    bump(&mut self.unattached_attr_count);
                }
            }
            for edge in &def.edges {
                let eid = ids::edge_id(def_key, edge.entity_id);
                if self.existing_edges.contains(eid.as_str()) {
                    if let Some(layer_idx) = edge.layer.or(self.untagged_layer) {
                        if let Some(layer_id) = self
                            .tag_layer_ids
                            .get(layer_idx.index())
                            .and_then(Option::as_ref)
                        {
                            self.layer_items
                                .entry(layer_id.clone())
                                .or_default()
                                .push(PresentationItem::Edge { edge: eid.clone() });
                        }
                    }
                    self.emit_dicts(
                        "edge",
                        edge.entity_id,
                        &AttributeTarget::Edge(eid),
                        edge.attr_dicts,
                    )?;
                } else if !edge.attr_dicts.is_empty() {
                    bump(&mut self.unattached_attr_count);
                }
            }
            for curve in &def.curves {
                if curve.attr_dicts.is_empty() {
                    continue;
                }
                let cid = ids::curve_id(def_key, curve.entity_id);
                if self.existing_curves.contains(cid.as_str()) {
                    self.emit_dicts(
                        "curve",
                        curve.entity_id,
                        &AttributeTarget::Curve(cid),
                        curve.attr_dicts,
                    )?;
                } else {
                    bump(&mut self.unattached_attr_count);
                }
            }
        }
        Ok(())
    }

    pub(super) fn emit_late_attributes(&mut self) -> Result<(), CodecError> {
        for (raw_def, def) in self.model.definitions.iter().enumerate() {
            let Some(def_key) = self.def_key_by_idx[raw_def] else {
                continue;
            };
            for text in &def.texts {
                if text.attr_dicts.is_empty() {
                    continue;
                }
                let pid = ids::pmi_id("text", def_key, text.entity_id);
                if self.existing_pmi.contains(pid.as_str()) {
                    self.emit_dicts(
                        "text",
                        text.entity_id,
                        &AttributeTarget::Pmi(pid),
                        text.attr_dicts,
                    )?;
                } else {
                    bump(&mut self.unattached_attr_count);
                }
            }
            for dim in &def.dimensions {
                if dim.attr_dicts.is_empty() {
                    continue;
                }
                let sem_pid = ids::pmi_id("dim-sem", def_key, dim.entity_id);
                let pres_pid = ids::pmi_id("dim-pres", def_key, dim.entity_id);
                let target_pid = if self.existing_pmi.contains(sem_pid.as_str()) {
                    Some(sem_pid)
                } else if self.existing_pmi.contains(pres_pid.as_str()) {
                    Some(pres_pid)
                } else {
                    None
                };
                if let Some(pid) = target_pid {
                    self.emit_dicts(
                        "dim",
                        dim.entity_id,
                        &AttributeTarget::Pmi(pid),
                        dim.attr_dicts,
                    )?;
                } else {
                    bump(&mut self.unattached_attr_count);
                }
            }
        }
        for mat in &self.model.materials {
            if mat.attr_dicts.is_empty() {
                continue;
            }
            let app_id = ids::appearance_id(mat.entity_id);
            if self.existing_appearances.contains(&app_id) {
                self.emit_dicts(
                    "mat",
                    mat.entity_id,
                    &AttributeTarget::Record {
                        arena: cadmpeg_core::nonblank_const!("appearances"),
                        id: Identity::from(app_id),
                    },
                    mat.attr_dicts,
                )?;
            } else {
                bump(&mut self.unattached_attr_count);
            }
        }
        for scene in &self.model.scenes {
            if scene.attr_dicts.is_empty() {
                continue;
            }
            let did = ids::drawing_id(scene.entity_id);
            if self.existing_drawings.contains(did.as_str()) {
                self.emit_dicts(
                    "scene",
                    scene.entity_id,
                    &AttributeTarget::Drawing(did),
                    scene.attr_dicts,
                )?;
            } else {
                bump(&mut self.unattached_attr_count);
            }
        }
        Ok(())
    }

    pub(super) fn emit_dicts(
        &mut self,
        scope: &str,
        owner_id: u64,
        target: &AttributeTarget,
        span: Span,
    ) -> Result<(), CodecError> {
        if span.is_empty() {
            return Ok(());
        }
        let dicts: Vec<&AttrDict> = self.model.dicts(span).iter().collect();
        for dict in dicts {
            let entries = self.model.dict_entries(dict);
            let mut classif_schemas = Vec::new();
            let mut classif_types = Vec::new();
            for entry in entries {
                let attr_name = format!("{}.{}", dict.name, entry.key);
                let values = self.convert_attr_value(&entry.value)?;
                self.push_typed_attr(scope, owner_id, target.clone(), &attr_name, values)?;

                if dict.name == "AppliedSchemaTypes" {
                    if let AttrValue::String(schema_type) = &entry.value {
                        if !schema_type.trim().is_empty() {
                            classif_schemas.push(Some(AttributeValue::String(entry.key.clone())));
                            classif_types.push(Some(AttributeValue::String(schema_type.clone())));
                        }
                    }
                }
            }
            if !classif_schemas.is_empty() {
                self.push_typed_attr(
                    scope,
                    owner_id,
                    target.clone(),
                    "skp.classification.schema",
                    classif_schemas,
                )?;
                self.push_typed_attr(
                    scope,
                    owner_id,
                    target.clone(),
                    "skp.classification.type",
                    classif_types,
                )?;
            }
        }
        Ok(())
    }

    fn convert_attr_value(
        &mut self,
        value: &AttrValue,
    ) -> Result<Vec<Option<AttributeValue>>, CodecError> {
        match value {
            AttrValue::Array(span) => {
                let items = self.model.attr_array(*span);
                let has_nested = items.iter().any(|item| matches!(item, AttrValue::Array(_)));
                if has_nested {
                    return Ok(vec![Some(AttributeValue::String(
                        self.serialize_nested_attr_json(value)?,
                    ))]);
                }
                let mut out = Vec::new();
                for item in items {
                    out.push(self.convert_scalar_attr(item)?);
                }
                Ok(out)
            }
            other => Ok(vec![self.convert_scalar_attr(other)?]),
        }
    }

    fn convert_scalar_attr(
        &mut self,
        value: &AttrValue,
    ) -> Result<Option<AttributeValue>, CodecError> {
        Ok(match value {
            AttrValue::Nil => None,
            AttrValue::Bool(b) => Some(AttributeValue::Boolean(*b)),
            AttrValue::Int32(i) => Some(AttributeValue::Integer(i64::from(*i))),
            AttrValue::Float64(f) => {
                let out = AttributeValue::float(*f);
                if out.is_none() {
                    bump(&mut self.nonfinite_attr_count);
                }
                out
            }
            AttrValue::Length(inches) => {
                let out = AttributeValue::quantity(inches * MM_PER_INCH, Quantity::LENGTH);
                if out.is_none() {
                    bump(&mut self.nonfinite_attr_count);
                }
                out
            }
            AttrValue::String(s) => Some(AttributeValue::String(s.clone())),
            AttrValue::Time(t) => Some(AttributeValue::Integer(i64::from(*t))),
            AttrValue::Point3d(p) => {
                let out = AttributeValue::vector(*p);
                if out.is_none() {
                    bump(&mut self.nonfinite_attr_count);
                }
                out
            }
            AttrValue::Vector3d(v) => {
                let out = AttributeValue::vector(*v);
                if out.is_none() {
                    bump(&mut self.nonfinite_attr_count);
                }
                out
            }
            AttrValue::Array(_) => Some(AttributeValue::String(
                self.serialize_nested_attr_json(value)?,
            )),
        })
    }

    fn serialize_nested_attr_json(&mut self, value: &AttrValue) -> Result<String, CodecError> {
        bump(&mut self.nested_array_count);
        let mut state = JsonWriter {
            model: self.model,
            out: String::new(),
            nodes: 0,
            truncated: false,
        };
        state.write_value(value, 0);
        if state.truncated {
            bump(&mut self.nested_array_truncated_count);
        }
        let bytes = u64_from_index(state.out.len());
        if bytes > 0 {
            self.ctx.retain_bytes(bytes, "skp.nested-attr-json")?;
        }
        Ok(state.out)
    }

    pub(super) fn push_i64_attr(
        &mut self,
        scope: &str,
        owner_id: u64,
        target: AttributeTarget,
        name: &str,
        value: u64,
    ) -> Result<(), CodecError> {
        let attr_val = match i64::try_from(value) {
            Ok(v) => AttributeValue::Integer(v),
            Err(_) => AttributeValue::String(value.to_string()),
        };
        self.push_typed_attr(scope, owner_id, target, name, vec![Some(attr_val)])
    }

    pub(super) fn push_typed_attr(
        &mut self,
        scope: &str,
        owner_id: u64,
        target: AttributeTarget,
        name: &str,
        values: Vec<Option<AttributeValue>>,
    ) -> Result<(), CodecError> {
        let mut id = ids::attribute_id(scope, owner_id, name);
        while self.existing_attr_ids.contains(&id) {
            let seq = self.attr_seq;
            self.attr_seq = self
                .attr_seq
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("skp attribute sequence overflow"))?;
            id = ids::attribute_id(scope, owner_id, &format!("{name}#{seq}"));
        }
        self.existing_attr_ids.insert(id.clone());
        self.ctx.charge_entities(1, "skp.attribute")?;
        self.ir.model.attributes.push(SourceAttribute {
            values,
            ..SourceAttribute::new(id, target.into(), name.to_owned())
        });
        Ok(())
    }
}

struct JsonWriter<'a> {
    model: &'a SkpModel,
    out: String,
    nodes: usize,
    truncated: bool,
}

impl JsonWriter<'_> {
    fn push_bounded(&mut self, fragment: &str) -> bool {
        let Some(next) = self.out.len().checked_add(fragment.len()) else {
            self.truncated = true;
            return false;
        };
        if next > MAX_ATTR_JSON_BYTES {
            self.truncated = true;
            return false;
        }
        self.out.push_str(fragment);
        true
    }

    fn write_number(&mut self, value: f64) {
        let text = match serde_json::Number::from_f64(value + 0.0) {
            Some(num) => num.to_string(),
            None => "null".to_owned(),
        };
        self.push_bounded(&text);
    }

    fn write_value(&mut self, value: &AttrValue, depth: usize) {
        let Some(next_nodes) = self.nodes.checked_add(1) else {
            self.truncated = true;
            return;
        };
        if next_nodes > MAX_ATTR_JSON_NODES || depth >= MAX_ATTR_ARRAY_DEPTH {
            self.truncated = true;
            self.push_bounded("null");
            return;
        }
        self.nodes = next_nodes;
        match value {
            AttrValue::Nil => {
                self.push_bounded("null");
            }
            AttrValue::Bool(b) => {
                self.push_bounded(if *b { "true" } else { "false" });
            }
            AttrValue::Int32(i) => {
                self.push_bounded(&i.to_string());
            }
            AttrValue::Float64(f) => self.write_number(*f),
            AttrValue::Length(inches) => self.write_number(inches * MM_PER_INCH),
            AttrValue::String(s) => {
                if let Ok(encoded) = serde_json::to_string(s) {
                    self.push_bounded(&encoded);
                } else {
                    self.push_bounded("null");
                }
            }
            AttrValue::Time(t) => {
                self.push_bounded(&t.to_string());
            }
            AttrValue::Point3d([x, y, z]) | AttrValue::Vector3d([x, y, z]) => {
                if self.push_bounded("[") {
                    self.write_number(*x);
                    if self.push_bounded(",") {
                        self.write_number(*y);
                        if self.push_bounded(",") {
                            self.write_number(*z);
                            self.push_bounded("]");
                        }
                    }
                }
            }
            AttrValue::Array(span) => {
                if !self.push_bounded("[") {
                    return;
                }
                let items = self.model.attr_array(*span);
                for (i, item) in items.iter().enumerate() {
                    if self.truncated {
                        break;
                    }
                    if i > 0 && !self.push_bounded(",") {
                        break;
                    }
                    let Some(next_depth) = depth.checked_add(1) else {
                        self.truncated = true;
                        break;
                    };
                    self.write_value(item, next_depth);
                }
                if !self.truncated {
                    self.push_bounded("]");
                }
            }
        }
    }
}

fn snake_key(key: &str) -> String {
    let mut out = String::new();
    for (idx, ch) in key.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}
