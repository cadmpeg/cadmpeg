// SPDX-License-Identifier: Apache-2.0
//! Pure XML data types and parsers for `3DXML` `CATMaterialRef`,
//! `CATRepImage`, and readable UTF-8 XML `TECHREP` `.3DRep` material files.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use roxmltree::Node;

use crate::xml_util::{self, ColorParse, MaterialTargetRef, RgbaColor};

// resource-cap: MAX_MATERIAL_PARAMS = 4
const MAX_MATERIAL_PARAMS: usize = 256;

// resource-cap: MAX_TEXTURE_LINKS = 4
const MAX_TEXTURE_LINKS: usize = 64;

// resource-cap: MAX_MATERIAL_REFS = 4
pub(crate) const MAX_MATERIAL_REFS: usize = 16_384;

pub(crate) const DEFAULT_TEXTURE_SLOT: &str = "generic_diffuse";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialRefRecord {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct TextureTransform {
    pub(crate) u_scale: Option<f64>,
    pub(crate) v_scale: Option<f64>,
    pub(crate) u_offset: Option<f64>,
    pub(crate) v_offset: Option<f64>,
    pub(crate) rotation_rad: Option<f64>,
    pub(crate) repeat_u: Option<bool>,
    pub(crate) repeat_v: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextureLinkRecord {
    pub(crate) target: MaterialTargetRef,
    pub(crate) slot: Option<String>,
    pub(crate) transform: TextureTransform,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct MaterialParams {
    pub(crate) diffuse: Option<RgbaColor>,
    pub(crate) ambient: Option<RgbaColor>,
    pub(crate) specular: Option<RgbaColor>,
    pub(crate) emissive: Option<RgbaColor>,
    pub(crate) opacity: Option<f64>,
    pub(crate) roughness: Option<f64>,
    pub(crate) shininess: Option<f64>,
    pub(crate) metallic: Option<f64>,
    pub(crate) uv_transform: TextureTransform,
    pub(crate) texture_links: Vec<TextureLinkRecord>,
    pub(crate) decoded_any: bool,
    pub(crate) had_error: bool,
    pub(crate) unreadable_fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MaterialDomainRecord {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    pub(crate) format: Option<String>,
    pub(crate) associated_file: Option<String>,
    pub(crate) color: Option<RgbaColor>,
    pub(crate) texture_links: Vec<TextureLinkRecord>,
    pub(crate) params: MaterialParams,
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
    pub(crate) format: Option<String>,
    pub(crate) mime_type: Option<String>,
    pub(crate) primary_file_name: Option<String>,
}

pub(crate) fn parse_material_ref_section(
    section: Node<'_, '_>,
    material_ref_count: &mut u64,
    material_refs: &mut Vec<MaterialRefRecord>,
    material_domains: &mut Vec<MaterialDomainRecord>,
    material_domain_instances: &mut Vec<MaterialDomainInstanceRecord>,
    associated_files: &mut Vec<String>,
) {
    for child in section.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "CATMatReference" => {
                xml_util::increment_u64(&mut *material_ref_count);
                if (*material_refs).len() < MAX_MATERIAL_REFS {
                    let id = xml_util::attr_non_empty(child, "id")
                        .unwrap_or_else(|| format!("mat_{}", (*material_refs).len()));
                    let name = xml_util::attr_non_empty(child, "name").or_else(|| {
                        child
                            .children()
                            .find(|c| {
                                c.is_element()
                                    && matches!(c.tag_name().name(), "V_Name" | "PLM_ExternalID")
                            })
                            .and_then(xml_util::trimmed_text)
                    });
                    (*material_refs).push(MaterialRefRecord { id, name });
                }
            }
            "MaterialDomain" => {
                let associated_file = xml_util::attr_non_empty(child, "associatedFile")
                    .or_else(|| xml_util::attr_non_empty(child, "href"))
                    .map(|raw| xml_util::normalize_associated_target(&raw))
                    .filter(|s| !s.is_empty());
                if let Some(ref target) = associated_file {
                    if !associated_files.iter().any(|existing| existing == target) {
                        associated_files.push(target.clone());
                    }
                }
                if (*material_domains).len() < MAX_MATERIAL_REFS {
                    let id = xml_util::attr_non_empty(child, "id")
                        .unwrap_or_else(|| format!("dom_{}", (*material_domains).len()));
                    let name = xml_util::attr_non_empty(child, "name");
                    let format = xml_util::attr_non_empty(child, "format");
                    let mut color = None;
                    let mut texture_links = Vec::new();
                    let mut params = MaterialParams::default();
                    for dom_child in child.children().filter(Node::is_element) {
                        parse_domain_child(dom_child, &mut color, &mut texture_links, &mut params);
                    }
                    if color.is_none() {
                        color = params.diffuse;
                    }
                    (*material_domains).push(MaterialDomainRecord {
                        id,
                        name,
                        format,
                        associated_file,
                        color,
                        texture_links,
                        params,
                    });
                }
            }
            "MaterialDomainInstance" if (*material_domain_instances).len() < MAX_MATERIAL_REFS => {
                let mut aggregated_by = xml_util::attr_non_empty(child, "aggregatedBy");
                let mut instance_of = xml_util::attr_non_empty(child, "instanceOf");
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
            }
            _ => {}
        }
    }
}

pub(crate) fn parse_rep_image_section(
    section: Node<'_, '_>,
    rep_image_count: &mut u64,
    rep_images: &mut Vec<RepImageRecord>,
    associated_files: &mut Vec<String>,
) {
    for child in section.children().filter(Node::is_element) {
        if child.tag_name().name() != "CATRepresentationImage" {
            continue;
        }
        xml_util::increment_u64(rep_image_count);
        let id = xml_util::attr_non_empty(child, "id")
            .unwrap_or_else(|| format!("img_{}", (*rep_images).len()));
        let name = xml_util::attr_non_empty(child, "name");
        let format = xml_util::attr_non_empty(child, "format");
        let associated_file = xml_util::attr_non_empty(child, "associatedFile")
            .or_else(|| xml_util::attr_non_empty(child, "href"))
            .map(|raw| xml_util::normalize_associated_target(&raw))
            .filter(|s| !s.is_empty());
        let mut mime_type = xml_util::attr_non_empty(child, "mimeType");
        let mut primary_file_name = None;

        for img_child in child.children().filter(Node::is_element) {
            match img_child.tag_name().name() {
                "V_PrimaryMimeType" => {
                    if let Some(val) = xml_util::trimmed_text(img_child) {
                        mime_type = Some(val);
                    }
                }
                "V_PrimaryFileName" => {
                    if let Some(val) = xml_util::trimmed_text(img_child) {
                        let norm = xml_util::normalize_associated_target(&val);
                        if !norm.is_empty() {
                            primary_file_name = Some(norm);
                        }
                    }
                }
                _ => {}
            }
        }

        if let Some(target) = associated_file.as_ref().or(primary_file_name.as_ref()) {
            if !associated_files.iter().any(|existing| existing == target) {
                associated_files.push(target.clone());
            }
        }

        if (*rep_images).len() < MAX_MATERIAL_REFS {
            (*rep_images).push(RepImageRecord {
                id,
                name,
                associated_file,
                format,
                mime_type,
                primary_file_name,
            });
        }
    }
}

fn parse_domain_child(
    node: Node<'_, '_>,
    color: &mut Option<RgbaColor>,
    texture_links: &mut Vec<TextureLinkRecord>,
    params: &mut MaterialParams,
) {
    match node.tag_name().name() {
        "SurfaceAttributes" => {
            if let ColorParse::Color(parsed) = xml_util::parse_surface_color(node) {
                *color = Some(parsed);
                if params.diffuse.is_none() {
                    params.diffuse = Some(parsed);
                }
                params.decoded_any = true;
            }
        }
        "Color" => {
            if let ColorParse::Color(parsed) = xml_util::parse_rgba_color_node(node) {
                *color = Some(parsed);
                if params.diffuse.is_none() {
                    params.diffuse = Some(parsed);
                }
                params.decoded_any = true;
            }
        }
        "PLMRelation" => {
            parse_plm_relation_links(node, texture_links);
        }
        "Parameter" | "Property" => {
            parse_parameter_node(node, params, texture_links);
        }
        "Texture" | "TextureMap" | "ImageRef" => {
            if let Some(link) = parse_texture_link_node(node, None) {
                push_texture_link(texture_links, link);
            }
        }
        "RenderingDomain" | "MaterialParameters" | "Parameters" | "Properties" => {
            for child in node.children().filter(Node::is_element) {
                parse_domain_child(child, color, texture_links, params);
            }
        }
        _ => {}
    }
}

fn parse_plm_relation_links(node: Node<'_, '_>, out: &mut Vec<TextureLinkRecord>) {
    let default_slot = xml_util::attr_non_empty(node, "slot")
        .or_else(|| xml_util::attr_non_empty(node, "role"))
        .or_else(|| xml_util::attr_non_empty(node, "type"));
    let parent_tf = parse_texture_transform_attrs(node);

    let mut found_child = false;
    for rel_child in node.children().filter(Node::is_element) {
        if let Some(mut link) = parse_texture_link_node(rel_child, default_slot.as_deref()) {
            found_child = true;
            merge_transform(&mut link.transform, &parent_tf);
            push_texture_link(out, link);
        }
    }
    if !found_child {
        if let Some(mut link) = parse_texture_link_node(node, default_slot.as_deref()) {
            merge_transform(&mut link.transform, &parent_tf);
            push_texture_link(out, link);
        }
    }
}

fn parse_texture_link_node(
    node: Node<'_, '_>,
    fallback_slot: Option<&str>,
) -> Option<TextureLinkRecord> {
    let raw_target = xml_util::attr_non_empty(node, "associatedFile")
        .or_else(|| attr_xlink_href(node))
        .or_else(|| xml_util::attr_non_empty(node, "href"))
        .or_else(|| xml_util::attr_non_empty(node, "imageRef"))
        .or_else(|| xml_util::attr_non_empty(node, "target"))
        .or_else(|| xml_util::trimmed_text(node))?;
    let target = xml_util::parse_urn_reference(&raw_target);
    if target.fragment.is_empty() && target.document.is_none() {
        return None;
    }
    let slot = xml_util::attr_non_empty(node, "slot")
        .or_else(|| xml_util::attr_non_empty(node, "role"))
        .or_else(|| xml_util::attr_non_empty(node, "channel"))
        .or_else(|| fallback_slot.map(str::to_owned));
    let transform = parse_texture_transform_attrs(node);
    Some(TextureLinkRecord {
        target,
        slot,
        transform,
    })
}

fn attr_xlink_href(node: Node<'_, '_>) -> Option<String> {
    node.attributes()
        .find(|attr| attr.name() == "href" && attr.namespace().is_some())
        .map(|attr| attr.value().trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn parse_texture_transform_attrs(node: Node<'_, '_>) -> TextureTransform {
    let mut tf = TextureTransform::default();
    if let Some(v) = parse_attr_f64(node, "uScale").or_else(|| parse_attr_f64(node, "scaleU")) {
        tf.u_scale = Some(v);
    }
    if let Some(v) = parse_attr_f64(node, "vScale").or_else(|| parse_attr_f64(node, "scaleV")) {
        tf.v_scale = Some(v);
    }
    if let Some(v) = parse_attr_f64(node, "uOffset").or_else(|| parse_attr_f64(node, "offsetU")) {
        tf.u_offset = Some(v);
    }
    if let Some(v) = parse_attr_f64(node, "vOffset").or_else(|| parse_attr_f64(node, "offsetV")) {
        tf.v_offset = Some(v);
    }
    if let Some(v) = parse_attr_f64(node, "rotation") {
        tf.rotation_rad = Some(v);
    } else if let Some(deg) = parse_attr_f64(node, "rotationDeg") {
        tf.rotation_rad = Some(deg.to_radians());
    }
    if let Some(b) =
        xml_util::attr_non_empty(node, "repeatU").and_then(|s| xml_util::parse_bool_flag(&s))
    {
        tf.repeat_u = Some(b);
    }
    if let Some(b) =
        xml_util::attr_non_empty(node, "repeatV").and_then(|s| xml_util::parse_bool_flag(&s))
    {
        tf.repeat_v = Some(b);
    }
    tf
}

pub(crate) fn merge_transform(target: &mut TextureTransform, fallback: &TextureTransform) {
    if target.u_scale.is_none() {
        target.u_scale = fallback.u_scale;
    }
    if target.v_scale.is_none() {
        target.v_scale = fallback.v_scale;
    }
    if target.u_offset.is_none() {
        target.u_offset = fallback.u_offset;
    }
    if target.v_offset.is_none() {
        target.v_offset = fallback.v_offset;
    }
    if target.rotation_rad.is_none() {
        target.rotation_rad = fallback.rotation_rad;
    }
    if target.repeat_u.is_none() {
        target.repeat_u = fallback.repeat_u;
    }
    if target.repeat_v.is_none() {
        target.repeat_v = fallback.repeat_v;
    }
}

pub(crate) fn push_texture_link(out: &mut Vec<TextureLinkRecord>, link: TextureLinkRecord) {
    if out.len() < MAX_TEXTURE_LINKS {
        out.push(link);
    }
}

fn parse_attr_f64(node: Node<'_, '_>, name: &str) -> Option<f64> {
    xml_util::attr_non_empty(node, name)?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

/// Parses a standard UTF-8 XML `TECHREP` `.3DRep` material parameter document.
/// Returns `None` when the payload is binary, non-UTF-8, malformed, or uses
/// DTDs, keeping `3dxml:material.decode-pending` honest.
pub(crate) fn parse_techrep_xml(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Result<MaterialParams, Vec<String>>, CodecError> {
    if !looks_like_techrep_xml_prefix(bytes) {
        return Ok(Err(Vec::new()));
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Ok(Err(Vec::new()));
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = match ctx.parse_xml(text, "3DXML TECHREP material") {
        Ok(doc) => doc,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(_) => return Ok(Err(Vec::new())),
    };

    let root = doc.root_element();
    let mut params = MaterialParams::default();
    let mut param_count: usize = 0;

    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let Some(next_count) = param_count.checked_add(1) else {
            params.had_error = true;
            break;
        };
        if next_count > MAX_MATERIAL_PARAMS.checked_mul(4).unwrap_or(1024) {
            params.had_error = true;
            break;
        }
        param_count = next_count;

        match node.tag_name().name() {
            "SurfaceAttributes" => match xml_util::parse_surface_color(node) {
                ColorParse::Color(c) => {
                    if params.diffuse.is_none() {
                        params.diffuse = Some(c);
                    }
                    params.decoded_any = true;
                }
                ColorParse::Invalid => {
                    params.had_error = true;
                    params
                        .unreadable_fields
                        .push("SurfaceAttributes".to_owned());
                }
                ColorParse::Absent => {}
            },
            "Parameter" | "Property" => {
                parse_parameter_node(node, &mut params, &mut Vec::new());
            }
            "Diffuse" | "DiffuseColor" | "BaseColor" => {
                parse_color_slot_node(node, ColorSlot::Diffuse, &mut params);
            }
            "Ambient" | "AmbientColor" => {
                parse_color_slot_node(node, ColorSlot::Ambient, &mut params);
            }
            "Specular" | "SpecularColor" => {
                parse_color_slot_node(node, ColorSlot::Specular, &mut params);
            }
            "Emissive" | "EmissiveColor" => {
                parse_color_slot_node(node, ColorSlot::Emissive, &mut params);
            }
            "Transparency" => {
                if let Some(t) = parse_scalar_value(node) {
                    if (0.0..=1.0).contains(&t) {
                        params.opacity = Some(1.0 - t);
                        params.decoded_any = true;
                    } else {
                        params.had_error = true;
                        params.unreadable_fields.push("Transparency".to_owned());
                    }
                } else {
                    params.had_error = true;
                    params.unreadable_fields.push("Transparency".to_owned());
                }
            }
            "Opacity" => {
                if let Some(o) = parse_scalar_value(node) {
                    if (0.0..=1.0).contains(&o) {
                        params.opacity = Some(o);
                        params.decoded_any = true;
                    } else {
                        params.had_error = true;
                        params.unreadable_fields.push("Opacity".to_owned());
                    }
                } else {
                    params.had_error = true;
                    params.unreadable_fields.push("Opacity".to_owned());
                }
            }
            "Roughness" => {
                if let Some(r) = parse_scalar_value(node) {
                    if (0.0..=1.0).contains(&r) {
                        params.roughness = Some(r);
                        params.decoded_any = true;
                    } else {
                        params.had_error = true;
                        params.unreadable_fields.push("Roughness".to_owned());
                    }
                } else {
                    params.had_error = true;
                    params.unreadable_fields.push("Roughness".to_owned());
                }
            }
            "Shininess" | "Glossiness" => {
                if let Some(s) = parse_scalar_value(node) {
                    if s >= 0.0 {
                        params.shininess = Some(s);
                        params.decoded_any = true;
                    } else {
                        params.had_error = true;
                        params
                            .unreadable_fields
                            .push(node.tag_name().name().to_owned());
                    }
                } else {
                    params.had_error = true;
                    params
                        .unreadable_fields
                        .push(node.tag_name().name().to_owned());
                }
            }
            "Metallic" | "Metalness" => {
                if let Some(m) = parse_scalar_value(node) {
                    if (0.0..=1.0).contains(&m) {
                        params.metallic = Some(m);
                        params.decoded_any = true;
                    } else {
                        params.had_error = true;
                        params
                            .unreadable_fields
                            .push(node.tag_name().name().to_owned());
                    }
                } else {
                    params.had_error = true;
                    params
                        .unreadable_fields
                        .push(node.tag_name().name().to_owned());
                }
            }
            "PLMRelation" => {
                let mut links = Vec::new();
                parse_plm_relation_links(node, &mut links);
                if !links.is_empty() {
                    params.decoded_any = true;
                }
                for link in links {
                    push_texture_link(&mut params.texture_links, link);
                }
            }
            "Texture" | "TextureMap" | "ImageRef" => {
                if let Some(link) = parse_texture_link_node(node, None) {
                    params.decoded_any = true;
                    push_texture_link(&mut params.texture_links, link);
                }
            }
            _ => {
                let mut children: Vec<_> = node.children().filter(Node::is_element).collect();
                children.reverse();
                stack.extend(children);
            }
        }
    }

    if params.decoded_any && !params.had_error {
        Ok(Ok(params))
    } else {
        Ok(Err(params.unreadable_fields))
    }
}

#[derive(Clone, Copy)]
enum ColorSlot {
    Diffuse,
    Ambient,
    Specular,
    Emissive,
}

fn parse_color_slot_node(node: Node<'_, '_>, slot: ColorSlot, params: &mut MaterialParams) {
    let parsed = match xml_util::parse_rgba_color_node(node) {
        ColorParse::Color(c) => ColorParse::Color(c),
        ColorParse::Invalid => ColorParse::Invalid,
        ColorParse::Absent => match xml_util::parse_surface_color(node) {
            ColorParse::Absent => parse_color_from_text_or_attr(node),
            other => other,
        },
    };
    match parsed {
        ColorParse::Color(c) => {
            match slot {
                ColorSlot::Diffuse => params.diffuse = Some(c),
                ColorSlot::Ambient => params.ambient = Some(c),
                ColorSlot::Specular => params.specular = Some(c),
                ColorSlot::Emissive => params.emissive = Some(c),
            }
            params.decoded_any = true;
        }
        ColorParse::Invalid => {
            params.had_error = true;
            params
                .unreadable_fields
                .push(node.tag_name().name().to_owned());
        }
        ColorParse::Absent => {}
    }
}

fn parse_parameter_node(
    node: Node<'_, '_>,
    params: &mut MaterialParams,
    extra_links: &mut Vec<TextureLinkRecord>,
) {
    let Some(name_raw) = xml_util::attr_non_empty(node, "name") else {
        return;
    };
    let name = name_raw.to_ascii_lowercase();
    match name.as_str() {
        "diffuse" | "diffusecolor" | "diffuse_color" | "basecolor" | "base_color" | "albedo"
        | "generic_diffuse" | "color" => {
            parse_color_slot_node(node, ColorSlot::Diffuse, params);
        }
        "ambient" | "ambientcolor" | "ambient_color" => {
            parse_color_slot_node(node, ColorSlot::Ambient, params);
        }
        "specular" | "specularcolor" | "specular_color" => {
            parse_color_slot_node(node, ColorSlot::Specular, params);
        }
        "emissive" | "emissivecolor" | "emissive_color" | "emission" => {
            parse_color_slot_node(node, ColorSlot::Emissive, params);
        }
        "transparency" | "generic_transparency" => {
            if let Some(t) = parse_scalar_value(node) {
                if (0.0..=1.0).contains(&t) {
                    params.opacity = Some(1.0 - t);
                    params.decoded_any = true;
                } else {
                    params.had_error = true;
                    params.unreadable_fields.push(name_raw.to_owned());
                }
            } else {
                params.had_error = true;
                params.unreadable_fields.push(name_raw.to_owned());
            }
        }
        "opacity" | "alpha" => {
            if let Some(o) = parse_scalar_value(node) {
                if (0.0..=1.0).contains(&o) {
                    params.opacity = Some(o);
                    params.decoded_any = true;
                } else {
                    params.had_error = true;
                    params.unreadable_fields.push(name_raw.to_owned());
                }
            } else {
                params.had_error = true;
                params.unreadable_fields.push(name_raw.to_owned());
            }
        }
        "roughness" | "generic_roughness" => {
            if let Some(r) = parse_scalar_value(node) {
                if (0.0..=1.0).contains(&r) {
                    params.roughness = Some(r);
                    params.decoded_any = true;
                } else {
                    params.had_error = true;
                    params.unreadable_fields.push(name_raw.to_owned());
                }
            } else {
                params.had_error = true;
                params.unreadable_fields.push(name_raw.to_owned());
            }
        }
        "shininess" | "glossiness" | "specular_gloss" | "exponent" => {
            if let Some(s) = parse_scalar_value(node) {
                if s >= 0.0 {
                    params.shininess = Some(s);
                    params.decoded_any = true;
                } else {
                    params.had_error = true;
                    params.unreadable_fields.push(name_raw.to_owned());
                }
            } else {
                params.had_error = true;
                params.unreadable_fields.push(name_raw.to_owned());
            }
        }
        "metallic" | "metalness" => {
            if let Some(m) = parse_scalar_value(node) {
                if (0.0..=1.0).contains(&m) {
                    params.metallic = Some(m);
                    params.decoded_any = true;
                } else {
                    params.had_error = true;
                    params.unreadable_fields.push(name_raw.to_owned());
                }
            } else {
                params.had_error = true;
                params.unreadable_fields.push(name_raw.to_owned());
            }
        }
        "uscale" | "u_scale" | "scaleu" | "scalex" | "scale_x" | "repeatu_scale" => {
            if let Some(v) = parse_scalar_value(node) {
                params.uv_transform.u_scale = Some(v);
                params.decoded_any = true;
            }
        }
        "vscale" | "v_scale" | "scalev" | "scaley" | "scale_y" | "repeatv_scale" => {
            if let Some(v) = parse_scalar_value(node) {
                params.uv_transform.v_scale = Some(v);
                params.decoded_any = true;
            }
        }
        "uoffset" | "u_offset" | "offsetu" | "offsetx" | "offset_x" => {
            if let Some(v) = parse_scalar_value(node) {
                params.uv_transform.u_offset = Some(v);
                params.decoded_any = true;
            }
        }
        "voffset" | "v_offset" | "offsetv" | "offsety" | "offset_y" => {
            if let Some(v) = parse_scalar_value(node) {
                params.uv_transform.v_offset = Some(v);
                params.decoded_any = true;
            }
        }
        "uvrotation" | "uv_rotation" | "rotation" => {
            if let Some(v) = parse_scalar_value(node) {
                params.uv_transform.rotation_rad = Some(v);
                params.decoded_any = true;
            }
        }
        "uvrotationdeg" | "uv_rotation_deg" | "rotationdeg" => {
            if let Some(deg) = parse_scalar_value(node) {
                params.uv_transform.rotation_rad = Some(deg.to_radians());
                params.decoded_any = true;
            }
        }
        "repeatu" | "repeat_u" => {
            if let Some(b) = xml_util::attr_non_empty(node, "value")
                .or_else(|| xml_util::trimmed_text(node))
                .and_then(|s| xml_util::parse_bool_flag(&s))
            {
                params.uv_transform.repeat_u = Some(b);
                params.decoded_any = true;
            }
        }
        "repeatv" | "repeat_v" => {
            if let Some(b) = xml_util::attr_non_empty(node, "value")
                .or_else(|| xml_util::trimmed_text(node))
                .and_then(|s| xml_util::parse_bool_flag(&s))
            {
                params.uv_transform.repeat_v = Some(b);
                params.decoded_any = true;
            }
        }
        "texture" | "textureimage" | "texture_image" | "diffusetexture" | "diffuse_texture"
        | "map" => {
            if let Some(raw) = xml_util::attr_non_empty(node, "associatedFile")
                .or_else(|| xml_util::attr_non_empty(node, "value"))
                .or_else(|| xml_util::trimmed_text(node))
            {
                let link = TextureLinkRecord {
                    target: xml_util::parse_urn_reference(&raw),
                    slot: Some(DEFAULT_TEXTURE_SLOT.to_owned()),
                    transform: parse_texture_transform_attrs(node),
                };
                params.decoded_any = true;
                push_texture_link(&mut params.texture_links, link.clone());
                push_texture_link(extra_links, link);
            }
        }
        _ => {}
    }
}

fn parse_scalar_value(node: Node<'_, '_>) -> Option<f64> {
    xml_util::attr_non_empty(node, "value")
        .or_else(|| xml_util::trimmed_text(node))?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn parse_color_from_text_or_attr(node: Node<'_, '_>) -> ColorParse {
    let Some(raw) =
        xml_util::attr_non_empty(node, "value").or_else(|| xml_util::trimmed_text(node))
    else {
        return ColorParse::Absent;
    };
    let mut vals = Vec::new();
    for token in raw.split(|c: char| c.is_ascii_whitespace() || c == ',') {
        if token.is_empty() {
            continue;
        }
        let Ok(v) = token.parse::<f64>() else {
            return ColorParse::Invalid;
        };
        // The colour owner judges the fourth value, the alpha.
        if !v.is_finite() || (vals.len() < 3 && !(0.0..=1.0).contains(&v)) {
            return ColorParse::Invalid;
        }
        vals.push(v);
    }
    match vals.as_slice() {
        [r, g, b] => ColorParse::Color(RgbaColor {
            r: *r,
            g: *g,
            b: *b,
            a: 1.0,
        }),
        [r, g, b, a] => ColorParse::Color(RgbaColor {
            r: *r,
            g: *g,
            b: *b,
            a: *a,
        }),
        _ => ColorParse::Invalid,
    }
}

fn looks_like_techrep_xml_prefix(bytes: &[u8]) -> bool {
    let trimmed = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let mut rest = trimmed;
    while let Some((&b, tail)) = rest.split_first() {
        if b.is_ascii_whitespace() {
            rest = tail;
        } else {
            break;
        }
    }
    if !rest.starts_with(b"<") {
        return false;
    }
    if rest
        .get(..9)
        .is_some_and(|head| head.eq_ignore_ascii_case(b"<!DOCTYPE"))
    {
        return false;
    }
    true
}
