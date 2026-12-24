// SPDX-License-Identifier: Apache-2.0
//! Reader for the package `materials.xml` member.
//!
//! Entities are keyed by their `name` attribute (`shared/bodyN`,
//! `shared/bodyN/bodyNsubM`, or an occurrence path). `MaterialColor1` and
//! `MaterialColor2` store RGB channels on the `0..=255` scale; `MaterialColor2`
//! holds the displayed diffuse colour when both are present.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::roxmltree::Node;
use cadmpeg_core::CodecError;

/// Parsed `materials.xml` table.
#[derive(Debug, Default)]
pub(super) struct MaterialsXml {
    /// Entities keyed by exact `name` attribute.
    pub(super) entities: BTreeMap<String, XmlMaterial>,
    /// Duplicate `<Entity>` entries whose contents differed from the first.
    pub(super) duplicate_entities: usize,
}

/// One `<Entity>` material entry.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct XmlMaterial {
    /// `MaterialProps` `Ambient` factor.
    pub(super) ambient: Option<f64>,
    /// `MaterialProps` `Diffuse` factor.
    pub(super) diffuse: Option<f64>,
    /// `MaterialProps` `Emission` factor.
    pub(super) emission: Option<f64>,
    /// `MaterialProps` `Shininess` factor.
    pub(super) shininess: Option<f64>,
    /// `MaterialProps` `Specular` factor.
    pub(super) specular: Option<f64>,
    /// `MaterialProps` `Transparency` (`0` opaque, `1` transparent).
    pub(super) transparency: Option<f64>,
    /// `RVAppearanceProps` `MaterialName`.
    pub(super) material_name: Option<String>,
    /// `RVAppearanceProps` `Reflectivity`.
    pub(super) reflectivity: Option<f64>,
    /// `RVAppearanceProps` `ColorMix`.
    pub(super) color_mix: Option<f64>,
    /// `RVAppearanceProps` `FaceWidth`.
    pub(super) face_width: Option<f64>,
    /// Basename of `RVAppearanceProps` `BumpTextureFilename` when non-empty.
    pub(super) bump_texture_name: Option<String>,
    /// `RVAppearanceProps` `BumpStrength` (metres in the source).
    pub(super) bump_strength: Option<f64>,
    /// `RVAppearanceProps` `DisplacementDistance` (metres in the source).
    pub(super) displacement_distance: Option<f64>,
    /// `RVAppearanceProps` `CustomBumpIsNormalMap`.
    pub(super) bump_is_normal_map: Option<bool>,
    /// `RVAppearanceProps` `CustomBumpIsStencilMap`.
    pub(super) bump_is_stencil_map: Option<bool>,
    /// `MaterialColor1` normalized to `0..=1` (from stored `0..=255`).
    pub(super) color1: Option<[f64; 3]>,
    /// `MaterialColor2` normalized to `0..=1` (from stored `0..=255`).
    pub(super) color2: Option<[f64; 3]>,
    /// Whether non-default planar projection basis (`UDir`/`VDir`/`Center`) is set.
    pub(super) has_custom_projection: bool,
    /// Optional `<TextureProps>` block.
    pub(super) texture: Option<XmlTexture>,
}

/// One `<TextureProps>` entry.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct XmlTexture {
    /// Basename of `TextureFilename` when non-empty.
    pub(super) file_name: Option<String>,
    /// Rotation angle in degrees.
    pub(super) angle_deg: Option<f64>,
    /// `TextureRenderMode`.
    pub(super) render_mode: Option<u32>,
    /// `TextureMirrored`, when present.
    pub(super) mirrored: Option<bool>,
    /// `TextureScale` `(u, v)`.
    pub(super) scale: Option<[f64; 2]>,
    /// `TextureTrans` `(x, y)`.
    pub(super) trans: Option<[f64; 2]>,
}

impl XmlMaterial {
    /// Resolved RGB colour normalized to `0..=1`: `MaterialColor2` wins over
    /// `MaterialColor1` because `MaterialColor2` matches the displayed stream
    /// colour across all colour forms.
    pub(super) fn colour(&self) -> Option<[f64; 3]> {
        self.color2.or(self.color1)
    }

    /// True when the texture metadata uses controls that neutral `TextureMap2d`
    /// or `BumpMap` cannot represent completely.
    pub(super) fn has_unmapped_texture_controls(&self) -> bool {
        self.has_custom_projection
            || self.bump_is_stencil_map == Some(true)
            || self.displacement_distance.is_some_and(|d| d > 0.0)
                && self.bump_texture_name.is_some()
            || self
                .texture
                .as_ref()
                .is_some_and(|t| t.mirrored == Some(true) || t.render_mode.is_some_and(|m| m > 1))
    }
}

/// Parses `materials.xml`. Resource-limit errors propagate as `Err`; malformed
/// XML returns an empty table with a warning string so valid geometry is still
/// decoded.
pub(super) fn parse(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
) -> Result<(MaterialsXml, Option<String>), CodecError> {
    let text = match std::str::from_utf8(view.window()) {
        Ok(text) => text,
        Err(error) => return Ok((MaterialsXml::default(), Some(format!("non-UTF-8: {error}")))),
    };
    let document = match ctx.parse_xml(text, "eDrawings materials.xml") {
        Ok(document) => document,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => return Ok((MaterialsXml::default(), Some(error.to_string()))),
    };
    let root = document.root_element();
    if root.tag_name().name() != "Materials" {
        return Ok((
            MaterialsXml::default(),
            Some(format!(
                "unexpected root element <{}>",
                root.tag_name().name()
            )),
        ));
    }
    let mut table = MaterialsXml {
        entities: BTreeMap::new(),
        duplicate_entities: 0,
    };
    for entity in root.children().filter(Node::is_element) {
        if entity.tag_name().name() != "Entity" {
            continue;
        }
        let Some(name) = entity
            .attribute("name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(material_node) = entity
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "Material")
        else {
            continue;
        };
        let mat = parse_material(material_node);
        match table.entities.entry(name.to_owned()) {
            Entry::Vacant(slot) => {
                slot.insert(mat);
            }
            Entry::Occupied(existing) => {
                if existing.get() != &mat {
                    table.duplicate_entities += 1;
                }
            }
        }
    }
    Ok((table, None))
}

impl MaterialsXml {
    /// Looks up a body entity (`shared/bodyN`) from any absolute or relative
    /// library path.
    pub(super) fn body(&self, library_path: &str) -> Option<&XmlMaterial> {
        let key = shared_body_key(library_path)?;
        self.entities.get(key)
    }

    /// Looks up a sub-segment entity (`shared/bodyN/bodyNsubM`).
    pub(super) fn sub(&self, library_path: &str, sub_name: &str) -> Option<&XmlMaterial> {
        let body = shared_body_key(library_path)?;
        let leaf = sub_name.rsplit('/').next().unwrap_or(sub_name);
        self.entities.get(&format!("{body}/{leaf}"))
    }

    /// Looks up a tree node entity by its full stream path (without a leading
    /// slash).
    pub(super) fn node(&self, full_path: &str) -> Option<&XmlMaterial> {
        let trimmed = full_path.trim_start_matches('/');
        self.entities.get(trimmed)
    }
}

/// Extracts `shared/body...` from an absolute or relative library segment path.
pub(super) fn shared_body_key(path: &str) -> Option<&str> {
    if path.starts_with("shared/body") {
        return Some(path);
    }
    path.find("/shared/body").map(|pos| &path[pos + 1..])
}

fn parse_material(node: Node<'_, '_>) -> XmlMaterial {
    let mut out = XmlMaterial::default();
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "MaterialProps" => {
                out.ambient = attr_f64(child, "Ambient");
                out.diffuse = attr_f64(child, "Diffuse");
                out.emission = attr_f64(child, "Emission");
                out.shininess = attr_f64(child, "Shininess");
                out.specular = attr_f64(child, "Specular");
                out.transparency = attr_f64(child, "Transparency");
            }
            "RVAppearanceProps" => {
                out.material_name = child
                    .attribute("MaterialName")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                out.reflectivity = attr_f64(child, "Reflectivity");
                out.color_mix = attr_f64(child, "ColorMix");
                out.face_width = attr_f64(child, "FaceWidth");
                out.bump_texture_name = basename_nonempty(child.attribute("BumpTextureFilename"));
                out.bump_strength = attr_f64(child, "BumpStrength");
                out.displacement_distance = attr_f64(child, "DisplacementDistance");
                out.bump_is_normal_map = attr_bool(child, "CustomBumpIsNormalMap");
                out.bump_is_stencil_map = attr_bool(child, "CustomBumpIsStencilMap");
                let mut udir = None;
                let mut vdir = None;
                let mut center = None;
                for sub in child.children().filter(Node::is_element) {
                    match sub.tag_name().name() {
                        "MaterialColor1" => out.color1 = attr_rgb_255(sub),
                        "MaterialColor2" => out.color2 = attr_rgb_255(sub),
                        "UDir" => udir = attr_xyz(sub),
                        "VDir" => vdir = attr_xyz(sub),
                        "Center" => center = attr_xyz(sub),
                        _ => {}
                    }
                }
                let default_basis = udir.is_none_or(|u| u == [1.0, 0.0, 0.0])
                    && vdir.is_none_or(|v| v == [0.0, 1.0, 0.0])
                    && center.is_none_or(|c| c == [0.0, 0.0, 0.0]);
                out.has_custom_projection = !default_basis;
            }
            "TextureProps" => {
                let mut tex = XmlTexture {
                    file_name: basename_nonempty(child.attribute("TextureFilename")),
                    angle_deg: attr_f64(child, "TextureAngle"),
                    render_mode: attr_u32(child, "TextureRenderMode"),
                    mirrored: attr_bool(child, "TextureMirrored"),
                    scale: None,
                    trans: None,
                };
                for sub in child.children().filter(Node::is_element) {
                    match sub.tag_name().name() {
                        "TextureScale" => {
                            if let (Some(u), Some(v)) = (attr_f64(sub, "u"), attr_f64(sub, "v")) {
                                tex.scale = Some([u, v]);
                            }
                        }
                        "TextureTrans" => {
                            if let (Some(x), Some(y)) = (attr_f64(sub, "x"), attr_f64(sub, "y")) {
                                tex.trans = Some([x, y]);
                            }
                        }
                        _ => {}
                    }
                }
                out.texture = Some(tex);
            }
            _ => {}
        }
    }
    out
}

/// Drops directory prefixes so author filesystem paths never leave the reader.
fn basename_nonempty(raw: Option<&str>) -> Option<String> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    let leaf = text.rsplit(['/', '\\']).next().unwrap_or(text).trim();
    (!leaf.is_empty()).then(|| leaf.to_owned())
}

fn attr_f64(node: Node<'_, '_>, name: &str) -> Option<f64> {
    node.attribute(name)?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn attr_u32(node: Node<'_, '_>, name: &str) -> Option<u32> {
    node.attribute(name)?.trim().parse::<u32>().ok()
}

fn attr_bool(node: Node<'_, '_>, name: &str) -> Option<bool> {
    match node.attribute(name)?.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn attr_xyz(node: Node<'_, '_>) -> Option<[f64; 3]> {
    Some([
        attr_f64(node, "x")?,
        attr_f64(node, "y")?,
        attr_f64(node, "z")?,
    ])
}

/// Reads `red`, `green`, `blue` on the `0..=255` scale into `0..=1`.
fn attr_rgb_255(node: Node<'_, '_>) -> Option<[f64; 3]> {
    let channel = |name: &str| {
        let value = attr_f64(node, name)?;
        Some((value / 255.0).clamp(0.0, 1.0))
    };
    Some([channel("red")?, channel("green")?, channel("blue")?])
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::{parse, shared_body_key};

    #[test]
    fn parses_materials_xml_scale_color2_precedence_and_strips_paths() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Materials MaterialsVersion="1.0" RealViewEnabled="true">
  <Entity name="shared/body4">
    <Material>
      <MaterialProps Transparency="0.75" Emission="0.1" Ambient="0.5" Diffuse="1" Specular="0.8" Shininess="0.3125"/>
      <RVAppearanceProps MaterialName="satinfinishaluminum" TextureMappingMode="41" FaceWidth="0" ColorForm="2" Reflectivity="0.5" ColorMix="0" SurfaceFinishShaderType="0" BumpTextureFilename="dir\finish_n.dds" BumpStrength="0.002" DisplacementDistance="0.001" CustomBumpIsNormalMap="true" CustomBumpIsStencilMap="false">
        <MaterialColor1 red="221" green="232" blue="255"/>
        <MaterialColor2 red="229" green="234" blue="237"/>
        <UDir x="1" y="0" z="0"/><VDir x="0" y="1" z="0"/><Center x="0" y="0" z="0"/>
      </RVAppearanceProps>
      <TextureProps TextureFilename="C:\Textures\sample.jpg" TextureAngle="90" TextureRenderMode="1" TextureMirrored="false">
        <TextureScale u="2.5" v="3.5"/><TextureTrans x="0.25" y="-0.5"/>
      </TextureProps>
    </Material>
  </Entity>
</Materials>"#;
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, view) = DecodeContext::from_root_bytes(xml.as_bytes(), &arena, &policy).unwrap();
        let (table, warning) = parse(&ctx, view).unwrap();
        assert!(warning.is_none());
        let entry = table
            .body("/include library/model_0_include/shared/body4")
            .expect("body entry");
        let colour = entry.colour().expect("colour");
        assert!((colour[0] - 229.0 / 255.0).abs() < 1e-9);
        assert!((colour[1] - 234.0 / 255.0).abs() < 1e-9);
        assert!((colour[2] - 237.0 / 255.0).abs() < 1e-9);
        assert_eq!(entry.transparency, Some(0.75));
        assert_eq!(entry.bump_texture_name.as_deref(), Some("finish_n.dds"));
        let tex = entry.texture.as_ref().expect("texture props");
        assert_eq!(tex.file_name.as_deref(), Some("sample.jpg"));
        assert_eq!(tex.scale, Some([2.5, 3.5]));
        assert_eq!(tex.trans, Some([0.25, -0.5]));
        assert_eq!(tex.angle_deg, Some(90.0));
        assert_eq!(
            shared_body_key("../../../../model_1_include/shared/body12"),
            Some("shared/body12")
        );
    }

    #[test]
    fn malformed_xml_returns_warning_without_failing() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, view) = DecodeContext::from_root_bytes(b"<Materials", &arena, &policy).unwrap();
        let (table, warning) = parse(&ctx, view).unwrap();
        assert!(table.entities.is_empty());
        assert!(warning.is_some());
    }

    #[test]
    fn duplicate_differing_entity_is_counted() {
        let xml = r#"<Materials>
  <Entity name="shared/body0"><Material><MaterialProps Transparency="0"/></Material></Entity>
  <Entity name="shared/body0"><Material><MaterialProps Transparency="0"/></Material></Entity>
  <Entity name="shared/body0"><Material><MaterialProps Transparency="0.5"/></Material></Entity>
</Materials>"#;
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, view) = DecodeContext::from_root_bytes(xml.as_bytes(), &arena, &policy).unwrap();
        let (table, warning) = parse(&ctx, view).unwrap();
        assert!(warning.is_none());
        assert_eq!(table.duplicate_entities, 1);
        assert_eq!(table.entities["shared/body0"].transparency, Some(0.0));
    }
}
