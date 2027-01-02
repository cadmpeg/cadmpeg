// SPDX-License-Identifier: Apache-2.0
//! Neutral targets and values of resolved XT attribute rows.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, BodyId, CoedgeId, EdgeId, FaceId, LoopId, ShellId, VertexId};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::AnnotationBuilder;

use crate::xt::attribute::{
    AttributeClass, AttributeFacts, AttributeFieldValue, AttributeInstance, AttributeUnresolved,
};
use crate::xt::identity::{XtIdScope, XtIdentityKind, XtProfiles, XtScopeRole};
use crate::xt::node_kind::NodeKind;
use crate::xt::topology::{Graph, Node};
use crate::xt::XtKind;

/// The annotation tag of every transferred type-81 attribute row.
pub(crate) const ATTRIBUTE_ANNOTATION_TAG: &str = "ENTITY_51_ATTRIBUTE";

pub(crate) const MONIKER_GUID_TABLE: &str = "MONIKER/GUID_TABLE_ATTRIB";

pub(crate) const MONIKER_DATA: &str = "MONIKER/MONIKER_DATA_ATTRIB";

pub(crate) const MONIKER_BODY_ID: &str = "MONIKER/BODY_ID_ATTRIB";

pub(crate) const SYSTEM_COLOUR: &str = "SDL/TYSA_COLOUR";

pub(crate) const SYSTEM_NAME: &str = "SDL/TYSA_NAME";

pub(crate) const SYSTEM_DENSITY: &str = "SDL/TYSA_DENSITY";

/// The row class name of a type-81 record whose type-80 class does not
/// resolve.
pub const UNRESOLVED_CLASS: &str = "XT_ATTRIBUTE";

const SYSTEM_DENSITY_FIELDS: [&str; 2] = ["density", "units"];

/// The attribute facts and graph record kinds of one decoded stream.
pub struct StreamAttributes {
    /// Global ordinal of the stream.
    pub ordinal: usize,
    pub(crate) owners: BTreeMap<u32, Vec<NodeKind>>,
    /// Attribute facts of the stream.
    pub facts: AttributeFacts,
}

#[derive(Default)]
struct LazyPositions(OnceCell<HashMap<String, usize>>);

impl LazyPositions {
    fn get<T>(&self, items: &[T], id: impl Fn(&T) -> &str, target: &str) -> Option<usize> {
        self.0
            .get_or_init(|| first_positions(items, id))
            .get(target)
            .copied()
    }
}

#[derive(Default)]
pub(crate) struct TopologyPositions {
    bodies: LazyPositions,
    shells: LazyPositions,
    faces: LazyPositions,
    loops: LazyPositions,
    coedges: LazyPositions,
    edges: LazyPositions,
    vertices: LazyPositions,
}

fn first_positions<T>(items: &[T], id: impl Fn(&T) -> &str) -> HashMap<String, usize> {
    let mut positions = HashMap::with_capacity(items.len());
    for (position, item) in items.iter().enumerate() {
        positions.entry(id(item).to_owned()).or_insert(position);
    }
    positions
}

impl TopologyPositions {
    fn body(&self, ir: &CadIr, id: &str) -> Option<usize> {
        self.bodies
            .get(&ir.geometry.bodies, |item| item.id.as_str(), id)
    }

    fn shell(&self, ir: &CadIr, id: &str) -> Option<usize> {
        self.shells
            .get(&ir.geometry.shells, |item| item.id.as_str(), id)
    }

    fn face(&self, ir: &CadIr, id: &str) -> Option<usize> {
        self.faces
            .get(&ir.geometry.faces, |item| item.id.as_str(), id)
    }

    fn loop_(&self, ir: &CadIr, id: &str) -> Option<usize> {
        self.loops
            .get(&ir.geometry.loops, |item| item.id.as_str(), id)
    }

    fn coedge(&self, ir: &CadIr, id: &str) -> Option<usize> {
        self.coedges
            .get(&ir.geometry.coedges, |item| item.id.as_str(), id)
    }

    fn edge(&self, ir: &CadIr, id: &str) -> Option<usize> {
        self.edges
            .get(&ir.geometry.edges, |item| item.id.as_str(), id)
    }

    fn vertex(&self, ir: &CadIr, id: &str) -> Option<usize> {
        self.vertices
            .get(&ir.geometry.vertices, |item| item.id.as_str(), id)
    }
}

/// Joins the attribute facts of one stream to the record kinds of its graph.
///
/// The result adds one [`AttributeUnresolved::ListUnresolved`] for every
/// topology attribute list that reaches a type-81 record that did not decode,
/// a duplicated record, or a record with no resolved class, and for every
/// topology record that owns a record with no resolved class.
#[must_use]
pub fn stream_attributes(
    graph: &Graph,
    ordinal: usize,
    mut facts: AttributeFacts,
) -> StreamAttributes {
    let owners = graph
        .nodes()
        .fold(BTreeMap::<u32, Vec<NodeKind>>::new(), |mut owners, node| {
            owners.entry(node.xmt()).or_default().push(node.kind());
            owners
        });
    let heads = LIST_OWNER_KINDS.into_iter().flat_map(|kind| {
        graph.of_kind(kind).filter_map(|node| {
            Some((
                node.attribute_field_offset()?,
                node.xmt(),
                attribute_list_head(node)?,
            ))
        })
    });
    let lists = list_facts(heads, &facts);
    facts.unresolved.extend(lists);
    StreamAttributes {
        ordinal,
        owners,
        facts,
    }
}

const LIST_OWNER_KINDS: [NodeKind; 6] = [
    NodeKind::Shell,
    NodeKind::Face,
    NodeKind::Loop,
    NodeKind::Edge,
    NodeKind::Fin,
    NodeKind::Vertex,
];

fn attribute_list_head(node: &Node) -> Option<u32> {
    let head = match node.kind() {
        NodeKind::Shell => node.shell_fields()?.attributes,
        NodeKind::Face => node.face_fields()?.attributes,
        NodeKind::Loop => node.loop_fields()?.attributes,
        NodeKind::Edge => node.edge_fields()?.attributes,
        NodeKind::Fin => node.fin_fields()?.attributes,
        NodeKind::Vertex => node.vertex_fields()?.attributes,
        _ => None,
    }?;
    Some(u32::from(head)).filter(|head| *head > 1)
}

fn list_facts(
    heads: impl IntoIterator<Item = (usize, u32, u32)>,
    facts: &AttributeFacts,
) -> Vec<AttributeUnresolved> {
    use cadmpeg_ir::identity_hash::FastBuildHasher;
    use std::collections::HashSet;
    let mut by_xmt: HashMap<u32, Option<&AttributeInstance>, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(facts.instances.len(), FastBuildHasher::default());
    let mut unclassified_owners: HashSet<u32, FastBuildHasher> = HashSet::default();
    for instance in &facts.instances {
        cadmpeg_core::decode::insert_unique(&mut by_xmt, u32::from(instance.xmt), instance);
        if instance.class_index.is_none() {
            unclassified_owners.insert(instance.owner_xmt);
        }
    }
    let refused = facts
        .unresolved
        .iter()
        .filter_map(|fact| match fact {
            AttributeUnresolved::InstanceRefused { xmt, .. } => Some(*xmt),
            _ => None,
        })
        .collect::<HashSet<u32, FastBuildHasher>>();
    let mut lists = Vec::new();
    let mut visited: HashSet<u32, FastBuildHasher> = HashSet::default();
    for (offset, owner, head) in heads {
        let mut unresolved = unclassified_owners.contains(&owner);
        visited.clear();
        let mut xmt = head;
        while !unresolved && xmt > 1 && visited.insert(xmt) {
            match by_xmt.get(&xmt) {
                Some(Some(instance)) if instance.class_index.is_some() => {
                    xmt = instance.next_xmt;
                }
                Some(_) => unresolved = true,
                None => {
                    unresolved = refused.contains(&xmt);
                    break;
                }
            }
        }
        if unresolved {
            lists.push(AttributeUnresolved::ListUnresolved {
                offset,
                list_xmt: head,
            });
        }
    }
    lists
}

/// Attaches the fields of every resolved type-81 attribute record to its
/// owner entities.
///
/// Each field that states a value yields one row named `{class}.{field}`,
/// where the field name is the type-99 name, the system attribute field
/// name, or `field{i}`. A record that states no field value yields one row
/// named by its class. A record whose class does not resolve takes the class
/// name [`UNRESOLVED_CLASS`] and resolves each field through the one value
/// record of any family at its reference. `labels` names the identity label of each stream
/// ordinal. A record whose owner resolves to no entity targets the
/// document. The system colour and name records also set their owner's
/// colour or name. The result holds the unresolved attribute facts of every
/// stream in stream order.
///
/// # Errors
///
/// Returns [`CodecError`] when an identity cannot be minted or a field value
/// leaves the neutral value range.
pub fn attach_attributes(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    profiles: XtProfiles<'_>,
    labels: &BTreeMap<usize, String>,
    streams: Vec<StreamAttributes>,
    decomposed: &BTreeMap<BodyId, Vec<BodyId>>,
) -> Result<Vec<(usize, AttributeUnresolved)>, CodecError> {
    let format = profiles.identity.format();
    let positions = TopologyPositions::default();
    let mut unresolved = Vec::new();
    for stream in streams {
        let label = labels.get(&stream.ordinal).map_or("", String::as_str);
        let scope = profiles
            .identity
            .scope(XtScopeRole::Stream(stream.ordinal))?;
        let source_stream = profiles
            .identity
            .stream_handle(stream.ordinal, XtKind::Plain.label())?;
        for instance in &stream.facts.instances {
            let class = instance
                .class_index
                .and_then(|index| stream.facts.classes.get(index));
            let class_name = class.map_or(UNRESOLVED_CLASS, |class| class.name.as_str());
            let owners = attribute_owner_targets(
                ir,
                &positions,
                &stream.owners,
                &scope,
                profiles,
                instance.owner_xmt,
                decomposed,
            )?;
            let mut targets: Vec<AttributeTarget> = Vec::new();
            if owners.is_empty() {
                targets.push(AttributeTarget::Document);
            }
            for owner in owners {
                let target = attribute_target(class_name, Some(owner));
                if !targets.contains(&target) {
                    targets.push(target);
                }
            }
            let rows = field_rows(class_name, class, &instance.fields)?;
            let xmt = u32::from(instance.xmt);
            if class_name == SYSTEM_COLOUR
                && system_colour(&instance.fields).is_some_and(|(_, refused)| refused)
            {
                unresolved.push((
                    stream.ordinal,
                    AttributeUnresolved::ColourAlphaRefused {
                        instance_offset: instance.offset,
                    },
                ));
            }
            for (position, target) in targets.iter().enumerate() {
                apply_system_attribute(ir, &positions, class_name, &instance.fields, target);
                for row in &rows {
                    let field = row
                        .field
                        .map_or_else(String::new, |field| format!("-{field}"));
                    let position = if targets.len() > 1 {
                        format!("-{position}")
                    } else {
                        String::new()
                    };
                    let key = format!("{format}:xt:attribute#{label}-{xmt}{field}{position}");
                    let id = AttributeId::mint(key).map_err(|error| {
                        CodecError::malformed(format!("XT attribute identity: {error}"))
                    })?;
                    annotations.note(
                        &id,
                        &source_stream,
                        cadmpeg_core::decode::u64_from_index(instance.offset),
                        Some(ATTRIBUTE_ANNOTATION_TAG),
                    );
                    ir.model.attributes.push(SourceAttribute {
                        values: row.values.iter().cloned().map(Some).collect(),
                        ..SourceAttribute::new(id, target.clone().into(), row.name.clone())
                    });
                }
            }
        }
        unresolved.extend(
            stream
                .facts
                .unresolved
                .into_iter()
                .map(|fact| (stream.ordinal, fact)),
        );
    }
    Ok(unresolved)
}

struct FieldRow {
    field: Option<usize>,
    name: String,
    values: Vec<AttributeValue>,
}

fn field_rows(
    class_name: &str,
    class: Option<&AttributeClass>,
    fields: &[AttributeFieldValue],
) -> Result<Vec<FieldRow>, CodecError> {
    let mut rows = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        if matches!(
            field,
            AttributeFieldValue::Absent | AttributeFieldValue::Unresolved
        ) {
            continue;
        }
        let name = field_name(class_name, class, index);
        let values = attribute_values(std::slice::from_ref(field))?;
        rows.push(FieldRow {
            field: Some(index),
            name: format!("{class_name}.{name}"),
            values,
        });
    }
    if rows.is_empty() {
        rows.push(FieldRow {
            field: None,
            name: class_name.to_owned(),
            values: Vec::new(),
        });
    }
    Ok(rows)
}

/// The name of one declared field: its type-99 name, its system attribute
/// field name, or `field{index}`.
fn field_name(class_name: &str, class: Option<&AttributeClass>, index: usize) -> String {
    if let Some(name) = class
        .and_then(|class| class.field_names.as_ref())
        .and_then(|list| list.names.get(index))
        .filter(|name| !name.text.is_empty())
    {
        return name.text.clone();
    }
    if class_name == SYSTEM_DENSITY {
        if let Some(name) = SYSTEM_DENSITY_FIELDS.get(index) {
            return (*name).to_owned();
        }
    }
    format!("field{index}")
}

pub(crate) fn attribute_owner_targets(
    ir: &CadIr,
    positions: &TopologyPositions,
    owners: &BTreeMap<u32, Vec<NodeKind>>,
    scope: &XtIdScope,
    profiles: XtProfiles<'_>,
    owner_xmt: u32,
    decomposed: &BTreeMap<BodyId, Vec<BodyId>>,
) -> Result<Vec<AttributeTarget>, CodecError> {
    let Some(kinds) = owners.get(&owner_xmt) else {
        return Ok(Vec::new());
    };
    let [kind] = kinds.as_slice() else {
        return Ok(Vec::new());
    };
    owner_target_for_kind(ir, positions, scope, profiles, *kind, owner_xmt, decomposed)
}

pub(crate) fn owner_target_for_kind(
    ir: &CadIr,
    positions: &TopologyPositions,
    scope: &XtIdScope,
    profiles: XtProfiles<'_>,
    kind: NodeKind,
    owner_xmt: u32,
    decomposed: &BTreeMap<BodyId, Vec<BodyId>>,
) -> Result<Vec<AttributeTarget>, CodecError> {
    let target = match kind {
        NodeKind::Body => {
            let id: BodyId = scope
                .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Body), owner_xmt)?;
            if let Some(derived) = decomposed.get(&id) {
                return Ok(derived.iter().cloned().map(AttributeTarget::Body).collect());
            }
            positions
                .body(ir, id.as_str())
                .is_some()
                .then_some(AttributeTarget::Body(id))
        }
        NodeKind::Shell => {
            let id: ShellId = scope
                .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Shell), owner_xmt)?;
            positions
                .shell(ir, id.as_str())
                .is_some()
                .then_some(AttributeTarget::Shell(id))
        }
        NodeKind::Face => {
            let id: FaceId = scope
                .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Face), owner_xmt)?;
            positions
                .face(ir, id.as_str())
                .is_some()
                .then_some(AttributeTarget::Face(id))
        }
        NodeKind::Loop => {
            let id: LoopId = scope
                .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Loop), owner_xmt)?;
            positions
                .loop_(ir, id.as_str())
                .is_some()
                .then_some(AttributeTarget::Loop(id))
        }
        NodeKind::Fin => {
            let id: CoedgeId = scope
                .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Coedge), owner_xmt)?;
            positions
                .coedge(ir, id.as_str())
                .is_some()
                .then_some(AttributeTarget::Coedge(id))
        }
        NodeKind::Edge => {
            let id: EdgeId = scope
                .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Edge), owner_xmt)?;
            positions
                .edge(ir, id.as_str())
                .is_some()
                .then_some(AttributeTarget::Edge(id))
        }
        NodeKind::Vertex => {
            let id: VertexId = scope
                .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Vertex), owner_xmt)?;
            positions
                .vertex(ir, id.as_str())
                .is_some()
                .then_some(AttributeTarget::Vertex(id))
        }
        _ => None,
    };
    Ok(target.into_iter().collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MonikerOwner {
    Body,
    Face,
}

fn moniker_owner(name: &str) -> Option<MonikerOwner> {
    match name {
        MONIKER_GUID_TABLE | MONIKER_BODY_ID => Some(MonikerOwner::Body),
        MONIKER_DATA => Some(MonikerOwner::Face),
        _ => None,
    }
}

#[must_use]
pub(crate) fn attribute_target(name: &str, owner: Option<AttributeTarget>) -> AttributeTarget {
    let Some(expected) = moniker_owner(name) else {
        return owner.unwrap_or(AttributeTarget::Document);
    };
    match owner {
        Some(target) if owner_family(&target) == Some(expected) => target,
        _ => AttributeTarget::Document,
    }
}

fn owner_family(target: &AttributeTarget) -> Option<MonikerOwner> {
    match target {
        AttributeTarget::Body(_) => Some(MonikerOwner::Body),
        AttributeTarget::Face(_) => Some(MonikerOwner::Face),
        _ => None,
    }
}

pub(crate) fn apply_system_attribute(
    ir: &mut CadIr,
    positions: &TopologyPositions,
    class: &str,
    fields: &[AttributeFieldValue],
    target: &AttributeTarget,
) {
    match class {
        SYSTEM_COLOUR => {
            let Some((color, _)) = system_colour(fields) else {
                return;
            };
            match target {
                AttributeTarget::Body(body_id) => {
                    let Some(body) = positions
                        .body(ir, body_id.as_str())
                        .and_then(|position| ir.geometry.bodies.get_mut(position))
                    else {
                        return;
                    };
                    if body.color.is_none() {
                        body.color = Some(color);
                    }
                }
                AttributeTarget::Face(face_id) => {
                    let Some(face) = positions
                        .face(ir, face_id.as_str())
                        .and_then(|position| ir.geometry.faces.get_mut(position))
                    else {
                        return;
                    };
                    if face.color.is_none() {
                        face.color = Some(color);
                    }
                }
                _ => {}
            }
        }
        SYSTEM_NAME => {
            let Some(name) = system_name(fields) else {
                return;
            };
            match target {
                AttributeTarget::Body(body_id) => {
                    let Some(body) = positions
                        .body(ir, body_id.as_str())
                        .and_then(|position| ir.geometry.bodies.get_mut(position))
                    else {
                        return;
                    };
                    if body.name.is_none() {
                        body.name = Some(name.to_owned());
                    }
                }
                AttributeTarget::Face(face_id) => {
                    let Some(face) = positions
                        .face(ir, face_id.as_str())
                        .and_then(|position| ir.geometry.faces.get_mut(position))
                    else {
                        return;
                    };
                    if face.name.is_none() {
                        face.name = Some(name.to_owned());
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// The colour, and whether its alpha is refused.
fn system_colour(fields: &[AttributeFieldValue]) -> Option<(Color, bool)> {
    let mut components = [0.0_f64; 4];
    let mut count = 0_usize;
    for field in fields {
        let AttributeFieldValue::Real(lane) = field else {
            return None;
        };
        for value in lane {
            let slot = components.get_mut(count)?;
            *slot = *value;
            count += 1;
        }
    }
    let components = match count {
        3 => [components[0], components[1], components[2], 1.0],
        4 => components,
        _ => return None,
    };
    let [red, green, blue, alpha] = components;
    Color::with_alpha_or_opaque(
        colour_component(red)?,
        colour_component(green)?,
        colour_component(blue)?,
        alpha,
    )
}

fn colour_component(value: f64) -> Option<f64> {
    (0.0..=1.0).contains(&value).then_some(value)
}

fn system_name(fields: &[AttributeFieldValue]) -> Option<&str> {
    match fields {
        [AttributeFieldValue::Text(text)] => Some(text.as_str()),
        _ => None,
    }
}

pub(crate) fn attribute_values(
    fields: &[AttributeFieldValue],
) -> Result<Vec<AttributeValue>, CodecError> {
    let mut values = Vec::new();
    for field in fields {
        match field {
            AttributeFieldValue::Integer(lane) | AttributeFieldValue::Tag(lane) => {
                values.extend(
                    lane.iter()
                        .map(|value| AttributeValue::Integer(i64::from(*value))),
                );
            }
            AttributeFieldValue::Real(lane) => {
                for value in lane {
                    values.push(finite_float(*value)?);
                }
            }
            AttributeFieldValue::Text(text) | AttributeFieldValue::Unicode(text) => {
                values.push(AttributeValue::String(text.clone()));
            }
            AttributeFieldValue::Point(lane)
            | AttributeFieldValue::Vector(lane)
            | AttributeFieldValue::Direction(lane) => {
                for vector in lane {
                    values.push(finite_vector(vector.iter().copied())?);
                }
            }
            AttributeFieldValue::Axis(lane) => {
                for axis in lane {
                    values.push(finite_vector(
                        axis.iter().flat_map(|vector| vector.iter().copied()),
                    )?);
                }
            }
            AttributeFieldValue::Absent | AttributeFieldValue::Unresolved => {}
        }
    }
    Ok(values)
}

fn finite_float(value: f64) -> Result<AttributeValue, CodecError> {
    AttributeValue::float(value)
        .ok_or_else(|| CodecError::malformed("XT attribute real value is not finite"))
}

fn finite_vector(components: impl IntoIterator<Item = f64>) -> Result<AttributeValue, CodecError> {
    AttributeValue::vector(components)
        .ok_or_else(|| CodecError::malformed("XT attribute vector value is not finite"))
}

#[cfg(test)]
mod tests;
