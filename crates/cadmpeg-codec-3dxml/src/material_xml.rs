// SPDX-License-Identifier: Apache-2.0
//! The records of the material and picture sections of a model document.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use roxmltree::Node;

use crate::osm::Rendering;
use crate::xml_util::{self, increment_u64, MaterialTargetRef};

// resource-cap: MAX_TEXTURE_LINKS = 4
const MAX_TEXTURE_LINKS: usize = 64;

// resource-cap: MAX_MATERIAL_REFS = 4
pub(crate) const MAX_MATERIAL_REFS: usize = 16_384;

// resource-cap: MAX_MATERIAL_CONNECTIONS = 4
const MAX_MATERIAL_CONNECTIONS: usize = 16_384;

const IDENTITY: [f64; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// A `<CATMatConnection>` record parsed during document ingestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialConnectionRecord {
    pub(crate) id: String,
    pub(crate) material: Option<MaterialTargetRef>,
    /// The instances that lead to what is dressed, outermost first.
    pub(crate) path: Vec<MaterialTargetRef>,
    pub(crate) layer: i64,
    /// Whether the connection moves the material's mapping.
    pub(crate) moved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialRefRecord {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MaterialDomainRecord {
    pub(crate) id: String,
    /// The feature file of the domain.
    pub(crate) associated_file: Option<String>,
    /// The pictures the domain names.
    pub(crate) texture_links: Vec<MaterialTargetRef>,
    /// What the feature file states, once the catalog has read it.
    pub(crate) rendering: Option<Rendering>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialDomainInstanceRecord {
    pub(crate) aggregated_by: Option<String>,
    pub(crate) instance_of: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepImageRecord {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    pub(crate) associated_file: Option<String>,
    pub(crate) primary_file_name: Option<String>,
}

pub(crate) fn parse_material_ref_section(
    section: Node<'_, '_>,
    material_ref_count: &mut u64,
    material_refs: &mut Vec<MaterialRefRecord>,
    material_domains: &mut Vec<MaterialDomainRecord>,
    material_domain_instances: &mut Vec<MaterialDomainInstanceRecord>,
    unread_elements: &mut BTreeMap<String, u64>,
    capped: &mut bool,
) {
    for child in section.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "CATMatReference" => {
                increment_u64(material_ref_count);
                if material_refs.len() < MAX_MATERIAL_REFS {
                    let id = xml_util::attr_non_empty(child, "id")
                        .unwrap_or_else(|| format!("mat_{}", material_refs.len()));
                    let name = xml_util::attr_non_empty(child, "name").or_else(|| {
                        child
                            .children()
                            .find(|c| {
                                c.is_element()
                                    && matches!(c.tag_name().name(), "V_Name" | "PLM_ExternalID")
                            })
                            .and_then(xml_util::trimmed_text)
                    });
                    material_refs.push(MaterialRefRecord { id, name });
                } else {
                    *capped = true;
                }
            }
            "MaterialDomain" => {
                let associated_file = xml_util::attr_non_empty(child, "associatedFile")
                    .map(|raw| xml_util::normalize_associated_target(&raw))
                    .filter(|s| !s.is_empty());
                if material_domains.len() < MAX_MATERIAL_REFS {
                    let id = xml_util::attr_non_empty(child, "id")
                        .unwrap_or_else(|| format!("dom_{}", material_domains.len()));
                    let mut texture_links = Vec::new();
                    for node in child
                        .children()
                        .filter(|node| {
                            node.tag_name().name() == "PLMRelation"
                                && node.children().any(|role| {
                                    role.tag_name().name() == "C_Role"
                                        && role.text().map(str::trim)
                                            == Some("CATMaterialReferenceToTextureLink")
                                })
                        })
                        .flat_map(|node| node.descendants())
                        .filter(|node| node.tag_name().name() == "id")
                        .filter_map(xml_util::trimmed_text)
                    {
                        if texture_links.len() < MAX_TEXTURE_LINKS {
                            texture_links.push(xml_util::parse_urn_reference(&node));
                        } else {
                            *capped = true;
                            break;
                        }
                    }
                    material_domains.push(MaterialDomainRecord {
                        id,
                        associated_file,
                        texture_links,
                        rendering: None,
                    });
                } else {
                    *capped = true;
                }
            }
            "MaterialDomainInstance" => {
                if material_domain_instances.len() < MAX_MATERIAL_REFS {
                    let mut aggregated_by = None;
                    let mut instance_of = None;
                    for inst_child in child.children().filter(Node::is_element) {
                        match inst_child.tag_name().name() {
                            "IsAggregatedBy" => aggregated_by = xml_util::trimmed_text(inst_child),
                            "IsInstanceOf" => instance_of = xml_util::trimmed_text(inst_child),
                            _ => {}
                        }
                    }
                    material_domain_instances.push(MaterialDomainInstanceRecord {
                        aggregated_by,
                        instance_of,
                    });
                } else {
                    *capped = true;
                }
            }
            other => {
                increment_u64(
                    unread_elements
                        .entry(format!("CATMaterialRef/{other}"))
                        .or_insert(0),
                );
            }
        }
    }
}

pub(crate) fn parse_rep_image_section(
    section: Node<'_, '_>,
    rep_image_count: &mut u64,
    rep_images: &mut Vec<RepImageRecord>,
    unread_elements: &mut BTreeMap<String, u64>,
    capped: &mut bool,
) {
    for child in section.children().filter(Node::is_element) {
        if child.tag_name().name() != "CATRepresentationImage" {
            increment_u64(
                unread_elements
                    .entry(format!("CATRepImage/{}", child.tag_name().name()))
                    .or_insert(0),
            );
            continue;
        }
        increment_u64(rep_image_count);
        let id = xml_util::attr_non_empty(child, "id")
            .unwrap_or_else(|| format!("img_{}", rep_images.len()));
        let name = xml_util::attr_non_empty(child, "name");
        let associated_file = xml_util::attr_non_empty(child, "associatedFile")
            .map(|raw| xml_util::normalize_associated_target(&raw))
            .filter(|s| !s.is_empty());
        let mut primary_file_name = None;

        for img_child in child.children().filter(Node::is_element) {
            if img_child.tag_name().name() == "V_PrimaryFileName" {
                if let Some(val) = xml_util::trimmed_text(img_child) {
                    let norm = xml_util::normalize_associated_target(&val);
                    if !norm.is_empty() {
                        primary_file_name = Some(norm);
                    }
                }
            }
        }

        if rep_images.len() < MAX_MATERIAL_REFS {
            rep_images.push(RepImageRecord {
                id,
                name,
                associated_file,
                primary_file_name,
            });
        } else {
            *capped = true;
        }
    }
}

pub(crate) fn parse_material_section(
    section: Node<'_, '_>,
    connections: &mut Vec<MaterialConnectionRecord>,
    unread_elements: &mut BTreeMap<String, u64>,
    unread_roles: &mut BTreeMap<String, u64>,
    capped: &mut bool,
) {
    for child in section.children().filter(Node::is_element) {
        if child.tag_name().name() != "CATMatConnection" {
            increment_u64(
                unread_elements
                    .entry(format!("CATMaterial/{}", child.tag_name().name()))
                    .or_insert(0),
            );
            continue;
        }
        if connections.len() >= MAX_MATERIAL_CONNECTIONS {
            *capped = true;
            continue;
        }
        connections.push(parse_connection(child, unread_roles));
    }
}

fn parse_connection(
    node: Node<'_, '_>,
    unread_roles: &mut BTreeMap<String, u64>,
) -> MaterialConnectionRecord {
    let mut connection = MaterialConnectionRecord {
        id: xml_util::attr_non_empty(node, "id").unwrap_or_default(),
        material: None,
        path: Vec::new(),
        layer: 0,
        moved: false,
    };
    for child in node.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        match name {
            "PLMRelation" => {
                let role = child
                    .children()
                    .find(|node| node.tag_name().name() == "C_Role")
                    .and_then(xml_util::trimmed_text);
                let ids = child
                    .descendants()
                    .filter(|node| node.tag_name().name() == "id")
                    .filter_map(xml_util::trimmed_text)
                    .map(|raw| xml_util::parse_urn_reference(&raw));
                match role.as_deref() {
                    Some("CATMaterialToReferenceLink") => {
                        connection.material = ids.into_iter().next();
                    }
                    Some("CATMaterialDressByLink") => {
                        connection.path = ids.collect();
                    }
                    Some(other) => {
                        increment_u64(unread_roles.entry(other.to_owned()).or_insert(0));
                    }
                    None => {
                        increment_u64(unread_roles.entry("(unnamed role)".to_owned()).or_insert(0));
                    }
                }
            }
            "V_Layer" => {
                if let Some(text) = xml_util::trimmed_text(child) {
                    match text.parse() {
                        Ok(layer) => connection.layer = layer,
                        Err(_) => increment_u64(
                            unread_roles
                                .entry("V_Layer (invalid)".to_owned())
                                .or_insert(0),
                        ),
                    }
                }
            }
            _ => {
                let Some(position) = name
                    .strip_prefix("V_Matrix_")
                    .and_then(|number| number.parse::<usize>().ok())
                    .and_then(|number| number.checked_sub(1))
                else {
                    continue;
                };
                let value = xml_util::trimmed_text(child).and_then(|text| text.parse::<f64>().ok());
                connection.moved |= IDENTITY.get(position).copied() != value;
            }
        }
    }
    connection
}
