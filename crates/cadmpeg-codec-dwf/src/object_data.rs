// SPDX-License-Identifier: Apache-2.0
//! Bounded parsing for Autodesk `DWF` `objectDefinition.xml`, `content.xml`,
//! and `presentation.xml` payloads, plus PNG/JPEG thumbnail validation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{JPEG_MAGIC, PNG_MAGIC};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{AttributeId, BodyId, OccurrenceId, ProductDefinitionId, TessellationId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use roxmltree::Node;

// resource-cap: MAX_OBJECT_RECORDS = 4
const MAX_OBJECT_RECORDS: usize = 8_192;

// resource-cap: MAX_PROPERTIES_PER_OBJECT = 4
const MAX_PROPERTIES_PER_OBJECT: usize = 1_024;

// resource-cap: MAX_THUMBNAIL_BYTES = 2
pub(crate) const MAX_THUMBNAIL_BYTES: u64 = 16 * 1024 * 1024;

/// One decoded property key/value entry from `objectDefinition.xml` or `content.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectProperty {
    pub(crate) name: String,
    pub(crate) value: String,
    pub(crate) category: Option<String>,
}

/// One decoded `<Object>` definition record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectRecord {
    pub(crate) id: String,
    pub(crate) label: Option<String>,
    pub(crate) children: Vec<String>,
    pub(crate) property_refs: Vec<String>,
    pub(crate) properties: Vec<ObjectProperty>,
}

/// One decoded `<Instance>` record referencing an `<Object>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InstanceRecord {
    pub(crate) id: String,
    pub(crate) object_id: Option<String>,
    pub(crate) node: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) properties: Vec<ObjectProperty>,
}

/// Combined object/content/property metadata extracted from one or more XML parts.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ObjectDataModel {
    pub(crate) property_table: BTreeMap<String, ObjectProperty>,
    pub(crate) property_sets: BTreeMap<String, Vec<ObjectProperty>>,
    pub(crate) objects: Vec<ObjectRecord>,
    pub(crate) instances: Vec<InstanceRecord>,
    pub(crate) has_unsupported: bool,
    pub(crate) unsupported_reason: Option<String>,
}

impl ObjectDataModel {
    pub(crate) fn is_empty(&self) -> bool {
        self.property_table.is_empty()
            && self.property_sets.is_empty()
            && self.objects.is_empty()
            && self.instances.is_empty()
    }

    pub(crate) fn merge(&mut self, other: Self) {
        for (id, prop) in other.property_table {
            self.property_table.entry(id).or_insert(prop);
        }
        for (id, props) in other.property_sets {
            self.property_sets.entry(id).or_insert(props);
        }
        self.objects.extend(other.objects);
        self.instances.extend(other.instances);
        if other.has_unsupported {
            self.has_unsupported = true;
            if self.unsupported_reason.is_none() {
                self.unsupported_reason = other.unsupported_reason;
            }
        }
    }

    fn note_unsupported(&mut self, reason: impl Into<String>) {
        self.has_unsupported = true;
        if self.unsupported_reason.is_none() {
            self.unsupported_reason = Some(reason.into());
        }
    }
}

/// Parses an `objectDefinition.xml` or `content.xml` / `contentdefinition.xml`
/// document into an [`ObjectDataModel`].
pub(crate) fn parse_object_data_xml(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    member_label: &str,
) -> Result<ObjectDataModel, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed(format!("{member_label} is not valid UTF-8")))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "DWF object data XML")?;
    let root = doc.root_element();
    let mut model = ObjectDataModel::default();

    match root.tag_name().name() {
        "ObjectDefinition" | "GlobalObjectDefinition" => {
            parse_object_definition_root(root, &mut model);
        }
        "Content" | "ContentDefinition" => parse_content_root(root, &mut model),
        "Presentation" => parse_presentation_root(root, &mut model),
        other => {
            model.note_unsupported(format!("unsupported object-data root element `<{other}>`"));
        }
    }

    Ok(model)
}

fn parse_object_definition_root(root: Node<'_, '_>, model: &mut ObjectDataModel) {
    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Properties" => parse_properties_section(child, model),
            "PropertySets" => parse_property_sets_section(child, model),
            "Objects" => parse_objects_section(child, model),
            "Instances" => parse_instances_section(child, model),
            other => {
                model.note_unsupported(format!(
                    "unsupported `<ObjectDefinition>` child `<{other}>`"
                ));
            }
        }
    }
}

fn parse_content_root(root: Node<'_, '_>, model: &mut ObjectDataModel) {
    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Properties" => parse_properties_section(child, model),
            "PropertySets" => parse_property_sets_section(child, model),
            "Objects" => parse_objects_section(child, model),
            "Instances" => parse_instances_section(child, model),
            "SharedProperties" => parse_properties_section(child, model),
            other => {
                model.note_unsupported(format!("unsupported `<Content>` child `<{other}>`"));
            }
        }
    }
}

fn parse_presentation_root(root: Node<'_, '_>, model: &mut ObjectDataModel) {
    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Properties" => parse_properties_section(child, model),
            "Views" => {
                for view in child.children().filter(Node::is_element) {
                    if view.tag_name().name() != "View" {
                        model.note_unsupported(format!(
                            "unsupported `<Views>` child `<{}>`",
                            view.tag_name().name()
                        ));
                    }
                }
            }
            other => {
                model.note_unsupported(format!("unsupported `<Presentation>` child `<{other}>`"));
            }
        }
    }
}

fn parse_properties_section(node: Node<'_, '_>, model: &mut ObjectDataModel) {
    for prop_node in node.children().filter(Node::is_element) {
        if prop_node.tag_name().name() != "Property" {
            continue;
        }
        if model.property_table.len() >= MAX_OBJECT_RECORDS {
            model.note_unsupported("object-data property table exceeded MAX_OBJECT_RECORDS");
            break;
        }
        if let Some((key, prop)) = parse_property_node(prop_node) {
            model.property_table.insert(key, prop);
        }
    }
}

fn parse_property_sets_section(node: Node<'_, '_>, model: &mut ObjectDataModel) {
    for set_node in node.children().filter(Node::is_element) {
        if set_node.tag_name().name() != "PropertySet" {
            continue;
        }
        if model.property_sets.len() >= MAX_OBJECT_RECORDS {
            model.note_unsupported("object-data property sets exceeded MAX_OBJECT_RECORDS");
            break;
        }
        let Some(id) = non_empty_attr(set_node, "id") else {
            continue;
        };
        let mut props = Vec::new();
        for prop_node in set_node.children().filter(Node::is_element) {
            if prop_node.tag_name().name() != "Property" {
                continue;
            }
            if props.len() >= MAX_PROPERTIES_PER_OBJECT {
                model.note_unsupported("property set exceeded MAX_PROPERTIES_PER_OBJECT");
                break;
            }
            if let Some((_, prop)) = parse_property_node(prop_node) {
                props.push(prop);
            }
        }
        model.property_sets.insert(id, props);
    }
}

fn parse_objects_section(node: Node<'_, '_>, model: &mut ObjectDataModel) {
    for obj_node in node.children().filter(Node::is_element) {
        if obj_node.tag_name().name() != "Object" {
            continue;
        }
        if model.objects.len() >= MAX_OBJECT_RECORDS {
            model.note_unsupported("object definitions exceeded MAX_OBJECT_RECORDS");
            break;
        }
        let Some(id) = non_empty_attr(obj_node, "id") else {
            continue;
        };
        let label = non_empty_attr(obj_node, "label").or_else(|| non_empty_attr(obj_node, "name"));
        let children = split_id_list(obj_node.attribute("children").unwrap_or(""));
        let mut property_refs = split_id_list(obj_node.attribute("properties").unwrap_or(""));
        let mut inline_props = Vec::new();

        for sub in obj_node.children().filter(Node::is_element) {
            match sub.tag_name().name() {
                "Properties" => {
                    for p in sub.children().filter(Node::is_element) {
                        if p.tag_name().name() == "Property"
                            && inline_props.len() < MAX_PROPERTIES_PER_OBJECT
                        {
                            if let Some((_, prop)) = parse_property_node(p) {
                                inline_props.push(prop);
                            }
                        }
                    }
                }
                "Property" => {
                    if inline_props.len() < MAX_PROPERTIES_PER_OBJECT {
                        if let Some((_, prop)) = parse_property_node(sub) {
                            inline_props.push(prop);
                        }
                    }
                }
                "PropertySetRef" | "PropertyRef" => {
                    if let Some(ref_id) =
                        non_empty_attr(sub, "id").or_else(|| non_empty_attr(sub, "ref"))
                    {
                        property_refs.push(ref_id);
                    }
                }
                _ => {}
            }
        }

        model.objects.push(ObjectRecord {
            id,
            label,
            children,
            property_refs,
            properties: inline_props,
        });
    }
}

fn parse_instances_section(node: Node<'_, '_>, model: &mut ObjectDataModel) {
    for inst_node in node.children().filter(Node::is_element) {
        if inst_node.tag_name().name() != "Instance" {
            continue;
        }
        if model.instances.len() >= MAX_OBJECT_RECORDS {
            model.note_unsupported("object instances exceeded MAX_OBJECT_RECORDS");
            break;
        }
        let Some(id) = non_empty_attr(inst_node, "id") else {
            continue;
        };
        let object_id = non_empty_attr(inst_node, "object");
        let node_ref = non_empty_attr(inst_node, "node");
        let label =
            non_empty_attr(inst_node, "label").or_else(|| non_empty_attr(inst_node, "name"));
        let mut props = Vec::new();
        for sub in inst_node.children().filter(Node::is_element) {
            if sub.tag_name().name() == "Properties" {
                for p in sub.children().filter(Node::is_element) {
                    if p.tag_name().name() == "Property" && props.len() < MAX_PROPERTIES_PER_OBJECT
                    {
                        if let Some((_, prop)) = parse_property_node(p) {
                            props.push(prop);
                        }
                    }
                }
            }
        }
        model.instances.push(InstanceRecord {
            id,
            object_id,
            node: node_ref,
            label,
            properties: props,
        });
    }
}

fn parse_property_node(node: Node<'_, '_>) -> Option<(String, ObjectProperty)> {
    let name = non_empty_attr(node, "name")?;
    let value = non_empty_attr(node, "value")
        .or_else(|| {
            node.text()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let category = non_empty_attr(node, "category");
    let key = non_empty_attr(node, "id").unwrap_or_else(|| name.clone());
    Some((
        key,
        ObjectProperty {
            name,
            value,
            category,
        },
    ))
}

fn split_id_list(raw: &str) -> Vec<String> {
    raw.split(|ch: char| ch.is_ascii_whitespace() || ch == ',' || ch == ';')
        .map(str::trim)
        .filter(|tok| !tok.is_empty())
        .map(str::to_owned)
        .collect()
}

fn non_empty_attr(node: Node<'_, '_>, name: &str) -> Option<String> {
    let value = node.attribute(name)?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Validates that `bytes` is a supported PNG or JPEG thumbnail payload under
/// [`MAX_THUMBNAIL_BYTES`], returning its MIME media type.
pub(crate) fn validate_thumbnail(name: &str, bytes: &[u8]) -> Result<&'static str, String> {
    if bytes.is_empty() {
        return Err(format!("thumbnail `{name}` is empty"));
    }
    if u64_from_index(bytes.len()) > MAX_THUMBNAIL_BYTES {
        return Err(format!("thumbnail `{name}` exceeds MAX_THUMBNAIL_BYTES"));
    }
    if bytes.starts_with(&PNG_MAGIC) {
        return Ok("image/png");
    }
    if bytes.starts_with(&JPEG_MAGIC) {
        return Ok("image/jpeg");
    }
    Err(format!(
        "thumbnail `{name}` does not have a valid PNG or JPEG magic header"
    ))
}

/// Lookup table linking `objectDefinition.xml`/`content.xml` node IDs and
/// object names to lowered `ProductDefinition` / `Occurrence` records for
/// `DWF-04` binding with `.w3d` and `.w2d` geometry.
#[derive(Debug, Default)]
pub(crate) struct NodeBindings {
    by_node: BTreeMap<String, (ProductDefinitionId, OccurrenceId)>,
    by_name: BTreeMap<String, (ProductDefinitionId, OccurrenceId)>,
}

impl NodeBindings {
    /// Finds a matching `(ProductDefinitionId, OccurrenceId)` by explicit
    /// `node_id` first, then by exact (ASCII case-insensitive) segment name.
    pub(crate) fn match_target(
        &self,
        node_id: Option<&str>,
        name: &str,
    ) -> Option<(ProductDefinitionId, OccurrenceId)> {
        if let Some(nid) = node_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(hit) = self.by_node.get(nid) {
                return Some(hit.clone());
            }
        }
        let key = name.trim().to_ascii_lowercase();
        if !key.is_empty() {
            if let Some(hit) = self.by_name.get(&key) {
                return Some(hit.clone());
            }
        }
        None
    }

    /// Updates an existing occurrence's transform if it does not yet have one.
    pub(crate) fn attach_transform(ir: &mut CadIr, occ_id: &OccurrenceId, transform: Transform) {
        if let Some(occ) = ir.model.occurrences.iter_mut().find(|o| o.id == *occ_id) {
            if occ.transform.is_none() {
                occ.transform = Some(transform);
            }
        }
    }

    /// Attaches a `BodyId` directly to a bound `ProductDefinition`.
    pub(crate) fn attach_body(ir: &mut CadIr, def_id: &ProductDefinitionId, body_id: &BodyId) {
        if let Some(def) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|d| d.id == *def_id)
        {
            if !def.bodies.contains(body_id) {
                def.bodies.push(body_id.clone());
            }
        }
    }

    /// Binds W2D bodies/tessellations whose `(Node <id>)` or `SetObjectNode`
    /// matches an `objectDefinition.xml` / `content.xml` node entry.
    pub(crate) fn bind_w2d_geometry(
        &self,
        ir: &mut CadIr,
        root_def_id: &ProductDefinitionId,
        body_nodes: &[(BodyId, Option<String>)],
        tess_nodes: &[(TessellationId, Option<String>)],
    ) {
        for (body_id, node_opt) in body_nodes {
            if let Some((def_id, _)) = self.match_target(node_opt.as_deref(), "") {
                Self::attach_body(ir, &def_id, body_id);
                if let Some(root) = ir
                    .model
                    .product_definitions
                    .iter_mut()
                    .find(|d| d.id == *root_def_id)
                {
                    root.bodies.retain(|b| b != body_id);
                }
            }
        }
        for (tess_id, node_opt) in tess_nodes {
            if let Some((def_id, _)) = self.match_target(node_opt.as_deref(), "") {
                if let Some(tess) = ir.model.tessellations.iter_mut().find(|t| t.id == *tess_id) {
                    if let Meshed::Definition {
                        name,
                        color,
                        visible,
                        ..
                    } = tess.of.clone()
                    {
                        tess.of = Meshed::Definition {
                            definition: def_id,
                            name,
                            color,
                            visible,
                        };
                    }
                }
            }
        }
    }
}

/// Lowers an [`ObjectDataModel`] into `ProductDefinition`, `Occurrence`, and
/// `SourceAttribute` records under `root_def_id`, returning node bindings for
/// linking `.w3d` and `.w2d` geometry directly.
pub(crate) fn lower_object_data(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root_def_id: &ProductDefinitionId,
    model: &ObjectDataModel,
) -> Result<NodeBindings, CodecError> {
    let mut bindings = NodeBindings::default();
    if model.is_empty() {
        return Ok(bindings);
    }

    let mut def_ids: BTreeMap<String, ProductDefinitionId> = BTreeMap::new();
    let mut defs: BTreeMap<String, ProductDefinition> = BTreeMap::new();
    let mut attr_counter: usize = 0;
    let mut occ_counter: usize = 0;

    let mut referenced_children: BTreeSet<String> = BTreeSet::new();
    for obj in &model.objects {
        for child in &obj.children {
            referenced_children.insert(child.clone());
        }
    }

    for (idx, obj) in model.objects.iter().enumerate() {
        if def_ids.contains_key(&obj.id) {
            continue;
        }
        let def_id = ProductDefinitionId::mint(format!("dwf:model:product#obj-{idx}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF object product id: {e}")))?;
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(if obj.children.is_empty() {
            ProductDefinitionKind::Part
        } else {
            ProductDefinitionKind::Assembly
        });
        def.source_name.clone_from(&obj.label);
        def.title.clone_from(&obj.label);
        def_ids.insert(obj.id.clone(), def_id);
        defs.insert(obj.id.clone(), def);
    }

    // Link parent -> child object hierarchy using cycle-free occurrences.
    let mut edges: BTreeSet<(String, String)> = BTreeSet::new();
    for obj in &model.objects {
        if !defs.contains_key(&obj.id) {
            continue;
        }
        for child_ref in &obj.children {
            if child_ref == &obj.id {
                continue;
            }
            let Some(child_def_id) = def_ids.get(child_ref).cloned() else {
                continue;
            };
            if would_create_cycle(&obj.id, child_ref, &edges) {
                continue;
            }
            edges.insert((obj.id.clone(), child_ref.clone()));
            let occ_id = OccurrenceId::mint(format!("dwf:model:occurrence#obj-{occ_counter}"))
                .map_err(|e| CodecError::malformed(format!("invalid DWF occurrence id: {e}")))?;
            occ_counter = occ_counter
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("DWF occurrence count overflow"))?;
            let child_name = defs.get(child_ref).and_then(|d| d.source_name.clone());
            let mut occ = Occurrence::new(occ_id.clone(), child_def_id.clone(), None);
            occ.name = child_name;
            ctx.charge_entities(1, "DWF object hierarchy occurrence")?;
            ir.model.occurrences.push(occ);
            if let Some(parent_def) = defs.get_mut(&obj.id) {
                parent_def.occurrences.push(occ_id);
            }
        }
    }

    // Attach top-level objects (not referenced as children) under the root product definition.
    let mut root_occurrences = Vec::new();
    for obj in &model.objects {
        if referenced_children.contains(&obj.id) {
            continue;
        }
        let Some(child_def_id) = def_ids.get(&obj.id).cloned() else {
            continue;
        };
        let occ_id = OccurrenceId::mint(format!("dwf:model:occurrence#obj-{occ_counter}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF occurrence id: {e}")))?;
        occ_counter = occ_counter
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF occurrence count overflow"))?;
        let mut occ = Occurrence::new(occ_id.clone(), child_def_id.clone(), None);
        occ.name.clone_from(&obj.label);
        ctx.charge_entities(1, "DWF root object occurrence")?;
        ir.model.occurrences.push(occ);
        if let Some(label) = &obj.label {
            bindings
                .by_name
                .entry(label.trim().to_ascii_lowercase())
                .or_insert_with(|| (child_def_id.clone(), occ_id.clone()));
        }
        root_occurrences.push(occ_id);
    }

    // Emit object properties.
    for obj in &model.objects {
        let Some(def_id) = def_ids.get(&obj.id) else {
            continue;
        };
        for prop_ref in &obj.property_refs {
            if let Some(prop) = model.property_table.get(prop_ref) {
                emit_property_attr(
                    ctx,
                    ir,
                    AttributeTarget::ProductDefinition(def_id.clone()),
                    prop,
                    &mut attr_counter,
                )?;
            } else if let Some(props) = model.property_sets.get(prop_ref) {
                for prop in props {
                    emit_property_attr(
                        ctx,
                        ir,
                        AttributeTarget::ProductDefinition(def_id.clone()),
                        prop,
                        &mut attr_counter,
                    )?;
                }
            }
        }
        for prop in &obj.properties {
            emit_property_attr(
                ctx,
                ir,
                AttributeTarget::ProductDefinition(def_id.clone()),
                prop,
                &mut attr_counter,
            )?;
        }
    }

    // Emit instances referencing objects.
    for inst in &model.instances {
        let Some(obj_ref) = &inst.object_id else {
            continue;
        };
        let Some(proto_id) = def_ids.get(obj_ref).cloned() else {
            continue;
        };
        let occ_id = OccurrenceId::mint(format!("dwf:model:occurrence#inst-{occ_counter}"))
            .map_err(|e| {
                CodecError::malformed(format!("invalid DWF instance occurrence id: {e}"))
            })?;
        occ_counter = occ_counter
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF occurrence count overflow"))?;
        let mut occ = Occurrence::new(occ_id.clone(), proto_id.clone(), None);
        occ.name
            .clone_from(&inst.label.clone().or_else(|| inst.node.clone()));
        ctx.charge_entities(1, "DWF instance occurrence")?;
        ir.model.occurrences.push(occ);
        root_occurrences.push(occ_id.clone());

        if let Some(node_ref) = &inst.node {
            bindings
                .by_node
                .entry(node_ref.trim().to_owned())
                .or_insert_with(|| (proto_id.clone(), occ_id.clone()));
            emit_property_attr(
                ctx,
                ir,
                AttributeTarget::Occurrence(occ_id.clone()),
                &ObjectProperty {
                    name: "dwf.node".to_owned(),
                    value: node_ref.clone(),
                    category: None,
                },
                &mut attr_counter,
            )?;
        }
        for prop in &inst.properties {
            emit_property_attr(
                ctx,
                ir,
                AttributeTarget::Occurrence(occ_id.clone()),
                prop,
                &mut attr_counter,
            )?;
        }
    }

    // Emit standalone property-table entries not already referenced by an object.
    let referenced_prop_keys: BTreeSet<&str> = model
        .objects
        .iter()
        .flat_map(|obj| obj.property_refs.iter().map(String::as_str))
        .collect();
    for (key, prop) in &model.property_table {
        if referenced_prop_keys.contains(key.as_str()) {
            continue;
        }
        emit_property_attr(
            ctx,
            ir,
            AttributeTarget::ProductDefinition(root_def_id.clone()),
            prop,
            &mut attr_counter,
        )?;
    }

    for (_, def) in defs {
        ctx.charge_entities(1, "DWF object product definition")?;
        ir.model.product_definitions.push(def);
    }

    if let Some(root_def) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == *root_def_id)
    {
        if !root_occurrences.is_empty() && root_def.kind.is_none() {
            root_def.kind = Some(ProductDefinitionKind::Assembly);
        }
        root_def.occurrences.extend(root_occurrences);
    }

    Ok(bindings)
}

fn emit_property_attr(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    target: AttributeTarget,
    prop: &ObjectProperty,
    counter: &mut usize,
) -> Result<(), CodecError> {
    let id = AttributeId::mint(format!("dwf:model:attribute#{counter}"))
        .map_err(|e| CodecError::malformed(format!("invalid DWF attribute id: {e}")))?;
    *counter = counter
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("DWF attribute count overflow"))?;
    let name = match &prop.category {
        Some(cat) if !cat.is_empty() => format!("{cat}.{}", prop.name),
        _ => prop.name.clone(),
    };
    let values = vec![Some(AttributeValue::String(prop.value.clone()))];
    ctx.charge_entities(1, "DWF object attribute")?;
    ir.model.attributes.push(SourceAttribute {
        values,
        ..SourceAttribute::new(id, InstanceTarget::new(target), name)
    });
    Ok(())
}

fn would_create_cycle(parent: &str, child: &str, edges: &BTreeSet<(String, String)>) -> bool {
    let mut stack = vec![child];
    let mut visited = BTreeSet::new();
    while let Some(node) = stack.pop() {
        if node == parent {
            return true;
        }
        if !visited.insert(node) {
            continue;
        }
        for (src, dst) in edges {
            if src == node {
                stack.push(dst.as_str());
            }
        }
    }
    false
}
