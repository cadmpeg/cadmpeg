// SPDX-License-Identifier: Apache-2.0
//! VFF material and style XML parsing and bounded texture member loading.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};

use cadmpeg_container::{ArchiveSnapshot, MemberPath};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{image_media_type, image_media_type_from_bytes};

use crate::model::{
    AttrDict, AttrEntry, AttrValue, DiagnosticKind, PbrProperties, Rgba, SkpModel, Span, Texture,
};

use super::model::ParsedAttrDict;
use super::tlv::{read_utf8_charged, unpack_abgr_u32};
use super::{
    open_optional_member, MemberBytes, MemberOpenError, MAX_ATTR_ARRAY_DEPTH, MAX_TEXTURE_BYTES,
    MAX_TEXTURE_MEMBERS, MAX_XML_BYTES, MAX_XML_MEMBERS, MAX_XML_NODES,
};

// ---------------------------------------------------------------------------
// Material & style XML parsing
// ---------------------------------------------------------------------------

fn read_archive_xml(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    name: &str,
    model: &mut SkpModel,
) -> Result<Option<String>, CodecError> {
    let bytes = match open_optional_member(ctx, snapshot, name, MAX_XML_BYTES, false, true) {
        Ok(bytes) => bytes,
        Err(MemberOpenError::Fatal(error)) => return Err(error),
        Err(MemberOpenError::Rejected(reason) | MemberOpenError::OverBudget(reason)) => {
            model.push_diagnostic(DiagnosticKind::XmlError, reason, None);
            return Ok(None);
        }
    };
    let Ok(text) = std::str::from_utf8(bytes.as_slice()) else {
        model.push_diagnostic(
            DiagnosticKind::XmlError,
            format!("`{name}` is not valid UTF-8"),
            None,
        );
        return Ok(None);
    };
    if ctx
        .admit_optional(u64_from_index(text.len()), 0, "skp xml text")
        .is_err()
    {
        model.push_diagnostic(
            DiagnosticKind::XmlError,
            format!("`{name}` exceeds remaining retained-byte allowance"),
            None,
        );
        return Ok(None);
    }
    Ok(Some(text.to_owned()))
}

enum CachedTexture {
    Loaded(Option<String>),
    OverBudget,
    Failed,
}

enum LoadedTexture {
    Bytes(Vec<u8>, Option<String>),
    Reused(Option<String>),
    Missing,
}

fn read_texture_bytes(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    member_path: &str,
    texture_count: &mut usize,
    tex_cache: &mut HashMap<String, CachedTexture>,
    model: &mut SkpModel,
) -> Result<LoadedTexture, CodecError> {
    if let Some(cached) = tex_cache.get(member_path) {
        return Ok(match cached {
            CachedTexture::Loaded(mime) => LoadedTexture::Reused(mime.clone()),
            CachedTexture::OverBudget | CachedTexture::Failed => LoadedTexture::Missing,
        });
    }
    if *texture_count >= MAX_TEXTURE_MEMBERS {
        if *texture_count == MAX_TEXTURE_MEMBERS {
            model.push_diagnostic(
                DiagnosticKind::TextureError,
                format!("texture member cap of {MAX_TEXTURE_MEMBERS} reached"),
                None,
            );
            if let Some(next) = MAX_TEXTURE_MEMBERS.checked_add(1) {
                *texture_count = next;
            }
        }
        return Ok(LoadedTexture::Missing);
    }
    if MemberPath::of(member_path) != MemberPath::File {
        model.push_diagnostic(
            DiagnosticKind::TextureError,
            format!("texture member path `{member_path}` is invalid"),
            None,
        );
        tex_cache.insert(member_path.to_owned(), CachedTexture::Failed);
        return Ok(LoadedTexture::Missing);
    }
    if let Some(next) = texture_count.checked_add(1) {
        *texture_count = next;
    }
    let payload =
        match open_optional_member(ctx, snapshot, member_path, MAX_TEXTURE_BYTES, true, true) {
            Ok(bytes) => bytes,
            Err(MemberOpenError::Fatal(error)) => return Err(error),
            Err(MemberOpenError::OverBudget(_)) => {
                model.over_budget_textures.push(member_path.to_owned());
                tex_cache.insert(member_path.to_owned(), CachedTexture::OverBudget);
                return Ok(LoadedTexture::Missing);
            }
            Err(MemberOpenError::Rejected(reason)) => {
                model.push_diagnostic(DiagnosticKind::TextureError, reason, None);
                tex_cache.insert(member_path.to_owned(), CachedTexture::Failed);
                return Ok(LoadedTexture::Missing);
            }
        };
    let bytes_len = payload.as_slice().len();
    if ctx
        .admit_optional(u64_from_index(bytes_len), 0, "skp material texture")
        .is_err()
    {
        model.over_budget_textures.push(member_path.to_owned());
        tex_cache.insert(member_path.to_owned(), CachedTexture::OverBudget);
        return Ok(LoadedTexture::Missing);
    }
    model.charged_texture_members.insert(member_path.to_owned());
    let mime = image_media_type_from_bytes(payload.as_slice())
        .or_else(|| image_media_type(member_path))
        .map(str::to_owned);
    tex_cache.insert(member_path.to_owned(), CachedTexture::Loaded(mime.clone()));
    let owned = match payload {
        MemberBytes::Owned(vec) => vec,
        MemberBytes::Borrowed(view) => view.window().to_vec(),
    };
    Ok(LoadedTexture::Bytes(owned, mime))
}

struct TextureSpec<'a> {
    folder: &'a str,
    rel_path: Option<&'a str>,
    filename: Option<&'a str>,
    width_inches: Option<f64>,
    height_inches: Option<f64>,
}

fn load_material_texture(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    spec: &TextureSpec<'_>,
    texture_count: &mut usize,
    tex_cache: &mut HashMap<String, CachedTexture>,
    model: &mut SkpModel,
) -> Result<Texture, CodecError> {
    let member_path = spec
        .rel_path
        .map(|rel| rel.strip_prefix("./").unwrap_or(rel))
        .or(spec.filename)
        .and_then(|file| {
            let path = if file.starts_with("materials/") {
                file.to_owned()
            } else {
                format!("materials/{}/{file}", spec.folder)
            };
            if ctx
                .admit_optional(u64_from_index(path.len()), 0, "skp texture member path")
                .is_ok()
            {
                Some(path)
            } else {
                model.over_budget_textures.push(path);
                None
            }
        });
    let (image_bytes, mime) = if let Some(ref mp) = member_path {
        match read_texture_bytes(ctx, snapshot, mp, texture_count, tex_cache, model)? {
            LoadedTexture::Bytes(bytes, mime) => (Some(bytes), mime),
            LoadedTexture::Reused(mime) => (None, mime),
            LoadedTexture::Missing => (None, None),
        }
    } else {
        (None, None)
    };
    let filename = spec.filename.and_then(|s| {
        if ctx
            .admit_optional(u64_from_index(s.len()), 0, "skp texture filename")
            .is_ok()
        {
            Some(s.to_owned())
        } else {
            None
        }
    });
    Ok(Texture {
        filename,
        member_path,
        width_inches: spec.width_inches,
        height_inches: spec.height_inches,
        mime,
        image_bytes,
    })
}

fn parse_material_xml_doc(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    folder: &str,
    xml: &str,
    texture_count: &mut usize,
    tex_cache: &mut HashMap<String, CachedTexture>,
    model: &mut SkpModel,
) -> Result<Option<ParsedMaterialXml>, CodecError> {
    let doc = match roxmltree::Document::parse(xml) {
        Ok(doc) => doc,
        Err(error) => {
            model.push_diagnostic(
                DiagnosticKind::XmlError,
                format!("material XML parse failed: {error}"),
                None,
            );
            return Ok(None);
        }
    };
    let Some(mat_el) = doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name() == "material")
    else {
        return Ok(None);
    };
    let display_name = mat_el
        .attribute("name")
        .and_then(|s| read_utf8_charged(ctx, s.as_bytes(), model, "skp material display name"));
    let red = mat_el
        .attribute("colorRed")
        .and_then(|v| v.parse::<u8>().ok());
    let green = mat_el
        .attribute("colorGreen")
        .and_then(|v| v.parse::<u8>().ok());
    let blue = mat_el
        .attribute("colorBlue")
        .and_then(|v| v.parse::<u8>().ok());
    let raw_trans = mat_el
        .attribute("trans")
        .and_then(|v| v.parse::<f64>().ok());
    let use_alpha = mat_el.attribute("useTrans").is_some_and(|v| v == "1");
    let opacity = crate::model::opacity_from_transparency(use_alpha, raw_trans);
    let alpha = Some(opacity);
    let alpha_byte = cadmpeg_core::convert::unit_f64_to_u8(opacity);
    let color = match (red, green, blue) {
        (Some(r), Some(g), Some(b)) => Some(Rgba {
            r,
            g,
            b,
            a: alpha_byte,
        }),
        _ => None,
    };
    let material_type = mat_el.attribute("type").and_then(|v| v.parse::<u32>().ok());
    let colorize_type = mat_el
        .attribute("colorizeType")
        .and_then(|v| v.parse::<u32>().ok());
    let colorized = material_type == Some(2);

    let mut texture: Option<Texture> = None;
    let mut avg_color: Option<Rgba> = None;
    if let Some(tex_el) = mat_el
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "texture")
    {
        avg_color = tex_el
            .attribute("avgColor")
            .and_then(|v| v.parse::<u32>().ok())
            .map(unpack_abgr_u32);
        let filename = tex_el.attribute("textureFilename");
        let width_inches = tex_el
            .attribute("xScale")
            .and_then(|v| v.parse::<f64>().ok());
        let height_inches = tex_el
            .attribute("yScale")
            .and_then(|v| v.parse::<f64>().ok());
        let img_rel = tex_el
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "image")
            .and_then(|n| n.attribute("path").or_else(|| n.attribute("file_name")));
        texture = Some(load_material_texture(
            ctx,
            snapshot,
            &TextureSpec {
                folder,
                rel_path: img_rel,
                filename,
                width_inches,
                height_inches,
            },
            texture_count,
            tex_cache,
            model,
        )?);
    }

    let pbr = if let Some(el) = mat_el
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "pbrMR")
    {
        let child_text = |name: &str| {
            el.children()
                .find(|n| n.is_element() && n.tag_name().name() == name)
                .and_then(|n| n.text())
                .map(str::trim)
        };
        let mat_label = display_name.as_deref().unwrap_or(folder);
        let parse_pbr_f64 = |name: &str, raw: Option<&str>, model: &mut SkpModel| -> Option<f64> {
            let raw = raw?;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            match trimmed.parse::<f64>() {
                Ok(v) if v.is_finite() => Some(v),
                _ => {
                    model.push_diagnostic(
                        DiagnosticKind::XmlError,
                        format!("material `{mat_label}` `<pbrMR>` field `{name}` is unreadable: `{raw}`"),
                        None,
                    );
                    None
                }
            }
        };
        let pbr_x_scale = parse_pbr_f64("xScale", el.attribute("xScale"), model);
        let pbr_y_scale = parse_pbr_f64("yScale", el.attribute("yScale"), model);
        let mut read_pbr_tex = |tag_name: &str| -> Result<Option<Texture>, CodecError> {
            let Some(tex_el) = el
                .children()
                .find(|n| n.is_element() && n.tag_name().name() == tag_name)
            else {
                return Ok(None);
            };
            let filename = tex_el
                .attribute("file_name")
                .or_else(|| tex_el.attribute("path"));
            let rel = tex_el
                .attribute("path")
                .or_else(|| tex_el.attribute("file_name"));
            load_material_texture(
                ctx,
                snapshot,
                &TextureSpec {
                    folder,
                    rel_path: rel,
                    filename,
                    width_inches: pbr_x_scale,
                    height_inches: pbr_y_scale,
                },
                texture_count,
                tex_cache,
                model,
            )
            .map(Some)
        };
        let metallic_texture = read_pbr_tex("metallic_texture")?;
        let roughness_texture = read_pbr_tex("roughness_texture")?;
        let normal_texture = read_pbr_tex("normal_texture")?;
        let ao_texture = read_pbr_tex("occlusion_texture")?;
        let normal_style = child_text("normalMapStyle")
            .filter(|v| !v.is_empty())
            .and_then(|v| match v.parse::<u32>() {
                Ok(style) => Some(style),
                Err(_) => {
                    model.push_diagnostic(
                        DiagnosticKind::XmlError,
                        format!("material `{mat_label}` `<pbrMR>` field `normalMapStyle` is unreadable: `{v}`"),
                        None,
                    );
                    None
                }
            });
        Some(PbrProperties {
            metallic_enabled: child_text("enable_metalness").map(|v| v == "1"),
            metallic_factor: parse_pbr_f64("metallicFactor", child_text("metallicFactor"), model),
            metallic_texture,
            roughness_enabled: child_text("enable_roughness").map(|v| v == "1"),
            roughness_factor: parse_pbr_f64(
                "roughnessFactor",
                child_text("roughnessFactor"),
                model,
            ),
            roughness_texture,
            normal_enabled: child_text("enable_normal").map(|v| v == "1"),
            normal_scale: parse_pbr_f64("normalScale", child_text("normalScale"), model),
            normal_style,
            normal_texture,
            ao_enabled: child_text("enable_occlusion").map(|v| v == "1"),
            ao_strength: parse_pbr_f64("occlusionStrength", child_text("occlusionStrength"), model),
            ao_texture,
        })
    } else {
        None
    };

    let xml_budget = WorkBudget::new(MAX_XML_NODES);
    let mut xml_capped = false;
    let mut attr_dicts: Vec<(String, Vec<(String, AttrValue)>)> = Vec::new();
    if let Some(dicts_el) = mat_el
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "AttributeDictionaries")
    {
        for dict_el in dicts_el
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "AttributeDictionary")
        {
            if !xml_budget.charge() {
                xml_capped = true;
                break;
            }
            let Some(dname) = dict_el.attribute("name") else {
                continue;
            };
            let Some(dname_owned) =
                read_utf8_charged(ctx, dname.as_bytes(), model, "skp xml attr dict name")
            else {
                break;
            };
            let mut entries = Vec::new();
            for attr_el in dict_el
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "Attribute")
            {
                if !xml_budget.charge() {
                    xml_capped = true;
                    break;
                }
                let Some(key) = attr_el.attribute("key") else {
                    continue;
                };
                let Some(key_owned) =
                    read_utf8_charged(ctx, key.as_bytes(), model, "skp xml attr key")
                else {
                    break;
                };
                let value =
                    parse_xml_attr_value(ctx, attr_el, 0, &xml_budget, &mut xml_capped, model);
                if ctx
                    .admit_optional(
                        u64_from_index(size_of::<AttrEntry>()),
                        1,
                        "skp xml attr entry",
                    )
                    .is_err()
                {
                    model.push_diagnostic(
                        DiagnosticKind::ResourceSkipped,
                        "XML attribute entry exceeds decode budget",
                        None,
                    );
                    break;
                }
                entries.push((key_owned, value));
            }
            if ctx
                .admit_optional(
                    u64_from_index(size_of::<AttrDict>()),
                    1,
                    "skp xml attr dict",
                )
                .is_err()
            {
                model.push_diagnostic(
                    DiagnosticKind::ResourceSkipped,
                    "XML attribute dictionary exceeds decode budget",
                    None,
                );
                break;
            }
            attr_dicts.push((dname_owned, entries));
        }
    }
    if xml_capped {
        model.push_diagnostic(
            DiagnosticKind::ScanCapped,
            format!("material XML `{folder}` exceeded node cap of {MAX_XML_NODES}"),
            None,
        );
    }

    Ok(Some(ParsedMaterialXml {
        display_name,
        color,
        avg_color,
        material_type,
        use_alpha,
        alpha,
        colorized,
        colorize_type,
        texture,
        pbr,
        attr_dicts,
    }))
}

fn parse_xml_attr_value(
    ctx: &DecodeContext<'_>,
    el: roxmltree::Node<'_, '_>,
    arr_depth: usize,
    xml_budget: &WorkBudget,
    xml_capped: &mut bool,
    model: &mut SkpModel,
) -> AttrValue {
    if arr_depth > MAX_ATTR_ARRAY_DEPTH || ctx.nesting_headroom() == 0 {
        model.push_diagnostic(
            DiagnosticKind::NestingExceeded,
            "XML attribute value nesting limit exceeded",
            None,
        );
        return AttrValue::Nil;
    }
    if !xml_budget.charge() {
        *xml_capped = true;
        return AttrValue::Nil;
    }
    let Ok(_guard) = ctx.enter_nested("skp xml attr value") else {
        model.push_diagnostic(
            DiagnosticKind::NestingExceeded,
            "XML attribute value recursion depth exceeded",
            None,
        );
        return AttrValue::Nil;
    };
    let type_code = el.attribute("type").unwrap_or("");
    let raw = el.text().unwrap_or("");
    match type_code {
        "4" => raw
            .trim()
            .parse::<i32>()
            .map_or(AttrValue::Nil, AttrValue::Int32),
        "6" => raw
            .trim()
            .parse::<f64>()
            .map_or(AttrValue::Nil, AttrValue::Float64),
        "7" => AttrValue::Bool(raw.trim() != "0" && !raw.trim().eq_ignore_ascii_case("false")),
        "9" => raw
            .trim()
            .parse::<u32>()
            .map_or(AttrValue::Nil, AttrValue::Time),
        "10" => read_utf8_charged(ctx, raw.as_bytes(), model, "skp xml attr string")
            .map_or(AttrValue::Nil, AttrValue::String),
        "11" => {
            let mut items = Vec::new();
            for v in el
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "value")
            {
                let Some(next_depth) = arr_depth.checked_add(1) else {
                    model.push_diagnostic(
                        DiagnosticKind::NestingExceeded,
                        "XML attribute value nesting limit exceeded",
                        None,
                    );
                    break;
                };
                let item = parse_xml_attr_value(ctx, v, next_depth, xml_budget, xml_capped, model);
                if ctx
                    .admit_optional(
                        u64_from_index(size_of::<AttrValue>()),
                        1,
                        "skp xml attr array item",
                    )
                    .is_err()
                {
                    model.push_diagnostic(
                        DiagnosticKind::ResourceSkipped,
                        "XML attribute array item exceeds decode budget",
                        None,
                    );
                    break;
                }
                items.push(item);
                if *xml_capped {
                    break;
                }
            }
            AttrValue::Array(model.push_attr_array(items))
        }
        _ => AttrValue::Nil,
    }
}

struct ParsedMaterialXml {
    display_name: Option<String>,
    color: Option<Rgba>,
    avg_color: Option<Rgba>,
    material_type: Option<u32>,
    use_alpha: bool,
    alpha: Option<f64>,
    colorized: bool,
    colorize_type: Option<u32>,
    texture: Option<Texture>,
    pbr: Option<PbrProperties>,
    attr_dicts: Vec<(String, Vec<(String, AttrValue)>)>,
}

fn merge_material_xml_attrs(
    ctx: &DecodeContext<'_>,
    model: &mut SkpModel,
    idx: usize,
    xml_dicts: Vec<ParsedAttrDict>,
) {
    if xml_dicts.is_empty() {
        return;
    }
    let existing_span = model.materials[idx].attr_dicts;
    if existing_span.is_empty() {
        model.materials[idx].attr_dicts = model.push_attr_dicts(xml_dicts);
        return;
    }
    let existing_slice = existing_span.slice(&model.attr_dicts);
    let existing_len = existing_slice.len();
    let new_dicts: Vec<ParsedAttrDict> = xml_dicts
        .into_iter()
        .filter(|(name, _)| !existing_slice.iter().any(|d| d.name == *name))
        .collect();
    if new_dicts.is_empty() {
        return;
    }
    let total_entries = new_dicts
        .iter()
        .try_fold(0usize, |acc, (_, entries)| acc.checked_add(entries.len()));
    let Some(total_entries) = total_entries else {
        return;
    };
    let Some(combined_len) = existing_len.checked_add(new_dicts.len()) else {
        return;
    };
    let start = model.attr_dicts.len();
    let entry_base = model.attr_entries.len();
    if Span::from_usize(start, combined_len).is_none()
        || Span::from_usize(entry_base, total_entries).is_none()
    {
        return;
    }
    let Some(dup_cost) =
        u64_from_index(existing_len).checked_mul(u64_from_index(size_of::<AttrDict>()))
    else {
        return;
    };
    if ctx
        .admit_optional(dup_cost, 0, "skp merged material attr dicts")
        .is_err()
    {
        model.push_diagnostic(
            DiagnosticKind::ResourceSkipped,
            "merged material XML attribute dictionaries exceed decode budget",
            Some(model.materials[idx].entity_id),
        );
        return;
    }
    let existing: Vec<AttrDict> = existing_span.slice(&model.attr_dicts).to_vec();
    model.attr_dicts.extend(existing);
    for (name, entries) in new_dicts {
        let entry_start = model.attr_entries.len();
        let entry_count = entries.len();
        for (key, value) in entries {
            model.attr_entries.push(AttrEntry { key, value });
        }
        let Some(entry_span) = Span::from_usize(entry_start, entry_count) else {
            model.attr_entries.truncate(entry_base);
            model.attr_dicts.truncate(start);
            return;
        };
        model.attr_dicts.push(AttrDict {
            name,
            entries: entry_span,
        });
    }
    let Some(span) = Span::from_usize(start, combined_len) else {
        model.attr_entries.truncate(entry_base);
        model.attr_dicts.truncate(start);
        return;
    };
    model.materials[idx].attr_dicts = span;
}

pub(super) fn load_material_xmls(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    model: &mut SkpModel,
    xml_count: &mut usize,
    texture_count: &mut usize,
) -> Result<(), CodecError> {
    let mut by_folder: HashMap<String, usize> = HashMap::new();
    let mut by_display: HashMap<String, usize> = HashMap::new();
    for (idx, mat) in model.materials.iter().enumerate() {
        if !mat.name.is_empty() {
            by_folder.insert(mat.name.clone(), idx);
        }
        if let Some(dn) = &mat.display_name {
            by_display.entry(dn.clone()).or_insert(idx);
        }
    }
    let mut members: Vec<String> = Vec::new();
    for entry in snapshot.entries() {
        if entry.name.starts_with("materials/") && entry.name.ends_with("/material.xml") {
            if *xml_count >= MAX_XML_MEMBERS {
                model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("XML member cap of {MAX_XML_MEMBERS} reached"),
                    None,
                );
                break;
            }
            let Some(next) = xml_count.checked_add(1) else {
                model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    "XML member counter overflowed",
                    None,
                );
                break;
            };
            *xml_count = next;
            members.push(entry.name.clone());
        }
    }
    let mut tex_cache: HashMap<String, CachedTexture> = HashMap::new();
    for member in members {
        let Some(rest) = member.strip_prefix("materials/") else {
            continue;
        };
        let Some(folder) = rest.strip_suffix("/material.xml") else {
            continue;
        };
        let Some(xml) = read_archive_xml(ctx, snapshot, &member, model)? else {
            continue;
        };
        let Some(parsed) = parse_material_xml_doc(
            ctx,
            snapshot,
            folder,
            &xml,
            texture_count,
            &mut tex_cache,
            model,
        )?
        else {
            continue;
        };
        let target_idx = by_folder.get(folder).copied().or_else(|| {
            parsed
                .display_name
                .as_deref()
                .and_then(|dn| by_folder.get(dn).or_else(|| by_display.get(dn)).copied())
        });
        if let Some(idx) = target_idx {
            let xml_attr_dicts = parsed.attr_dicts;
            let mat = &mut model.materials[idx];
            if let Some(ref dn) = parsed.display_name {
                by_display.entry(dn.clone()).or_insert(idx);
            }
            mat.display_name = parsed.display_name;
            mat.color = parsed.color;
            mat.avg_color = parsed.avg_color;
            mat.kind = parsed.material_type;
            mat.use_alpha = parsed.use_alpha;
            mat.alpha = parsed.alpha;
            mat.colorized = parsed.colorized;
            mat.colorize_type = parsed.colorize_type;
            mat.texture = parsed.texture;
            mat.pbr = parsed.pbr;
            mat.xml = Some(xml);
            merge_material_xml_attrs(ctx, model, idx, xml_attr_dicts);
        }
    }
    for layer in &mut model.layers {
        if let Some(mat_idx) = layer.material {
            if let Some(mat) = model.materials.get(mat_idx.index()) {
                layer.color = mat.color;
            }
        }
    }
    Ok(())
}

pub(super) fn load_style_xmls(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    model: &mut SkpModel,
    working_style_name: Option<&str>,
    xml_count: &mut usize,
) -> Result<(), CodecError> {
    let mut by_style_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, style) in model.styles.iter().enumerate() {
        by_style_name
            .entry(style.name.clone())
            .or_default()
            .push(idx);
    }
    let mut members: Vec<String> = Vec::new();
    for entry in snapshot.entries() {
        if entry.name.starts_with("styles/") && entry.name.ends_with("/style.xml") {
            if *xml_count >= MAX_XML_MEMBERS {
                model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("XML member cap of {MAX_XML_MEMBERS} reached"),
                    None,
                );
                break;
            }
            let Some(next) = xml_count.checked_add(1) else {
                model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    "XML member counter overflowed",
                    None,
                );
                break;
            };
            *xml_count = next;
            members.push(entry.name.clone());
        }
    }
    for member in members {
        let Some(xml) = read_archive_xml(ctx, snapshot, &member, model)? else {
            continue;
        };
        let Ok(doc) = roxmltree::Document::parse(&xml) else {
            model.push_diagnostic(
                DiagnosticKind::XmlError,
                format!("style XML parse failed for `{member}`"),
                None,
            );
            continue;
        };
        let Some(sty_el) = doc
            .descendants()
            .find(|node| node.is_element() && node.tag_name().name() == "style")
        else {
            continue;
        };
        let name = sty_el.attribute("name").unwrap_or("");
        let xml_budget = WorkBudget::new(MAX_XML_NODES);
        let mut props = BTreeMap::new();
        for item in sty_el
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "item")
        {
            if !xml_budget.charge() {
                model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("style XML `{member}` exceeded node cap of {MAX_XML_NODES}"),
                    None,
                );
                break;
            }
            if let Some(id) = item.attribute("id") {
                if let Some(val) = item
                    .children()
                    .find(|n| n.is_element() && n.tag_name().name() == "variant")
                    .and_then(|n| n.text())
                {
                    let trimmed = val.trim();
                    let Some(cost) = u64_from_index(size_of::<(String, String)>())
                        .checked_add(u64_from_index(id.len()))
                        .and_then(|c| c.checked_add(u64_from_index(trimmed.len())))
                    else {
                        model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            format!("style XML `{member}` property size overflowed"),
                            None,
                        );
                        break;
                    };
                    if ctx.admit_optional(cost, 1, "skp style property").is_err() {
                        model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            format!("style XML `{member}` property exceeds decode budget"),
                            None,
                        );
                        break;
                    }
                    props.insert(id.to_owned(), trimmed.to_owned());
                }
            }
        }
        let is_working = match working_style_name {
            Some(wn) if !wn.is_empty() => member == format!("styles/{wn}/style.xml"),
            _ => false,
        };
        if is_working && model.working_style_xml.is_none() {
            model.working_style_xml = Some(xml);
            continue;
        }
        if let Some(target_idx) = by_style_name.get(name).and_then(|slots| {
            slots
                .iter()
                .copied()
                .find(|&idx| model.styles[idx].xml.is_none())
        }) {
            let target = &mut model.styles[target_idx];
            if ctx
                .admit_optional(u64_from_index(member.len()), 0, "skp style member path")
                .is_ok()
            {
                target.member_path = Some(member);
            }
            target.xml = Some(xml);
            target.properties = props;
        }
    }
    Ok(())
}
