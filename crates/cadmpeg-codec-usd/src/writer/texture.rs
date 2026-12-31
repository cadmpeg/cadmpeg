// SPDX-License-Identifier: Apache-2.0
//! Writes the textures of an appearance (spec §15.6): a `UsdUVTexture`
//! network for the preview surface, `MaterialX` image nodes for the
//! `MaterialX` surface, and the texture inputs of an `OmniPBR` material.
//!
//! A texture reference's slot is the preview-surface input it drives; a
//! scalar input also names the image channel it reads, as `<input>.<c>`.

use cadmpeg_core::text::file_name;
use std::collections::BTreeSet;

use cadmpeg_core::decode::CompanionError;
use cadmpeg_ir::appearance::{Appearance, TextureAssetId, TextureRef};
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::math::normalize_zero;
use cadmpeg_ir::scalar::FiniteReal;

use super::text::{float, floats, identifier, quoted};
use super::Writer;
use crate::asset_path::asset;
use crate::schema::shading::{TextureSlot, TEXTURE_SLOTS};
use crate::schema::texture::SlotKind;
use crate::usdz;

const TEXTURE_DIRECTORY: &str = "textures";

pub(super) struct Planned<'ir> {
    pub(super) slot: &'static TextureSlot,
    pub(super) channel: char,
    pub(super) file: String,
    pub(super) texture: &'ir TextureRef,
}

impl Planned<'_> {
    fn input(&self) -> &'static str {
        self.slot.names[0]
    }

    fn coordinates(&self) -> String {
        self.texture
            .mapping
            .coordinates
            .as_ref()
            .map_or_else(|| "st".to_owned(), |name| name.as_str().to_owned())
    }

    fn scale(&self) -> Option<[f64; 2]> {
        let mapping = &self.texture.mapping;
        stated([mapping.u_scale, mapping.v_scale], 1.0)
    }

    fn translation(&self) -> Option<[f64; 2]> {
        let mapping = &self.texture.mapping;
        stated([mapping.u_offset, mapping.v_offset], 0.0)
    }

    fn rotation(&self) -> Option<f64> {
        let rotation = self.texture.mapping.rotation?;
        Some(rotation.get().to_degrees())
    }

    fn transformed(&self) -> bool {
        self.scale().is_some_and(|scale| scale != [1.0, 1.0])
            || self.rotation().is_some_and(|rotation| rotation != 0.0)
            || self
                .translation()
                .is_some_and(|translation| translation != [0.0, 0.0])
    }

    /// The `MaterialX` nodes that apply the mapping in order: the name and
    /// the node of each, its input for the coordinates, and its other input.
    /// `rotate2d` turns a vector clockwise by a positive amount.
    fn materialx_transform(
        &self,
    ) -> [Option<(&'static str, &'static str, &'static str, String)>; 3] {
        [
            self.scale()
                .filter(|scale| *scale != [1.0, 1.0])
                .map(|scale| {
                    let value = format!("float2 inputs:in2 = {}", floats(&scale));
                    ("Scale", "multiply", "in1", value)
                }),
            self.rotation()
                .filter(|rotation| *rotation != 0.0)
                .map(|rotation| {
                    let value = format!("float inputs:amount = {}", float(-rotation));
                    ("Rotate", "rotate2d", "in", value)
                }),
            self.translation()
                .filter(|translation| *translation != [0.0, 0.0])
                .map(|translation| {
                    let value = format!("float2 inputs:in2 = {}", floats(&translation));
                    ("Translate", "add", "in1", value)
                }),
        ]
    }
}

fn stated(pair: [Option<FiniteReal>; 2], unauthored: f64) -> Option<[f64; 2]> {
    pair.iter()
        .any(Option::is_some)
        .then(|| pair.map(|value| value.map_or(unauthored, FiniteReal::get)))
}

fn wrap(repeat: bool) -> &'static str {
    if repeat {
        "repeat"
    } else {
        "clamp"
    }
}

fn address(repeat: bool) -> &'static str {
    if repeat {
        "periodic"
    } else {
        "clamp"
    }
}

impl<'ir> Writer<'ir> {
    pub(super) fn planned_textures(&mut self, appearance: &'ir Appearance) -> Vec<Planned<'ir>> {
        let mut out: Vec<Planned<'ir>> = Vec::new();
        for texture in &appearance.textures {
            let (input, channel) = match texture.slot.split_once('.') {
                Some((input, channel)) => (input, channel.chars().next().unwrap_or('r')),
                None => (texture.slot.as_str(), 'r'),
            };
            let Some(slot) = TEXTURE_SLOTS.iter().find(|slot| slot.names[0] == input) else {
                self.unwritten
                    .reduced_appearances
                    .insert(appearance.id.to_string());
                continue;
            };
            if out.iter().any(|known| known.input() == slot.names[0]) {
                self.unwritten
                    .reduced_appearances
                    .insert(appearance.id.to_string());
                continue;
            }
            let Some(file) = self.texture_file(texture) else {
                self.unwritten
                    .reduced_appearances
                    .insert(appearance.id.to_string());
                continue;
            };
            out.push(Planned {
                slot,
                channel,
                file,
                texture,
            });
        }
        out.sort_by_key(|planned| {
            TEXTURE_SLOTS
                .iter()
                .position(|slot| std::ptr::eq(slot, planned.slot))
        });
        out
    }

    fn texture_file(&mut self, texture: &TextureRef) -> Option<String> {
        let TextureAssetId::Asset(id) = &texture.asset_guid else {
            return None;
        };
        let asset = self.ir.model.assets.get(*self.asset_indices.get(id)?)?;
        let named = asset
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str);
        let stated = texture
            .paths
            .first()
            .map(String::as_str)
            .or(named)
            .unwrap_or("texture");
        match &asset.content {
            AssetContent::External { uri } => {
                if self.package.is_none() {
                    if !crate::layers::is_absolute(uri.as_str()) {
                        self.unwritten.external_files.insert(uri.to_string());
                    }
                    return Some(uri.to_string());
                }
                let opened = self.assets.map_or_else(
                    || {
                        Err(CompanionError::Unread(
                            "no asset source was given".to_owned(),
                        ))
                    },
                    |assets| assets.open(None, uri.as_str(), usdz::MAX_MEMBER),
                );
                match opened {
                    Ok(file) if !file.bytes.is_empty() => {
                        self.member(named.unwrap_or(uri.as_str()), file.bytes)
                    }
                    Ok(_) => {
                        self.unwritten
                            .external_files
                            .insert(format!("{stated} (empty)"));
                        Some(uri.to_string())
                    }
                    Err(reason) => {
                        self.unwritten
                            .external_files
                            .insert(format!("{stated} ({reason})"));
                        Some(uri.to_string())
                    }
                }
            }
            AssetContent::Embedded { data } => {
                if self.package.is_none() {
                    let path = texture.paths.first()?.clone();
                    self.unwritten.external_files.insert(path.clone());
                    return Some(path);
                }
                self.member(named.unwrap_or("texture"), data.as_bytes().to_vec())
            }
        }
    }

    fn member(&mut self, name: &str, bytes: Vec<u8>) -> Option<String> {
        let members = self.package.as_mut()?;
        let hash = std::hash::BuildHasher::hash_one(self.member_indices.hasher(), &bytes);
        let bucket = self.member_indices.entry(hash).or_default();
        if let Some((known, _)) = bucket
            .iter()
            .filter_map(|&i| members.get(i))
            .find(|(_, held)| *held == bytes)
        {
            return Some(known.clone());
        }
        let base = Some(file_name(name.trim_end_matches(['/', '\\'])))
            .filter(|part| !part.is_empty())
            .unwrap_or("texture");
        let mut name = format!("{TEXTURE_DIRECTORY}/{base}");
        let ordinal = self.member_ordinals.entry(base.to_owned()).or_insert(1);
        while !self.member_names.insert(name.clone()) {
            name = format!("{TEXTURE_DIRECTORY}/{ordinal}_{base}");
            *ordinal += 1;
        }
        bucket.push(members.len());
        members.push((name.clone(), bytes));
        Some(name)
    }

    pub(super) fn preview_textures(
        &mut self,
        planned: &[Planned<'_>],
        path: &str,
    ) -> Vec<(String, String, String)> {
        let mut readers = BTreeSet::new();
        let mut connections = Vec::new();
        for texture in planned {
            let coordinates = texture.coordinates();
            let reader = format!("Primvar_{}", identifier(&coordinates));
            if readers.insert(reader.clone()) {
                self.prim_head("def Shader", &reader, &[]);
                self.out.open();
                self.out
                    .line("uniform token info:id = \"UsdPrimvarReader_float2\"");
                self.out
                    .line(&format!("string inputs:varname = {}", quoted(&coordinates)));
                self.out.line("float2 outputs:result");
                self.out.close();
            }
            let mut st = format!("{path}/{reader}.outputs:result");
            let input = texture.input();
            if texture.transformed() {
                let name = format!("Transform_{input}");
                self.prim_head("def Shader", &name, &[]);
                self.out.open();
                self.out.line("uniform token info:id = \"UsdTransform2d\"");
                self.out.line(&format!("float2 inputs:in.connect = <{st}>"));
                if let Some(scale) = texture.scale() {
                    self.out
                        .line(&format!("float2 inputs:scale = {}", floats(&scale)));
                }
                if let Some(rotation) = texture.rotation() {
                    self.out
                        .line(&format!("float inputs:rotation = {}", float(rotation)));
                }
                if let Some(translation) = texture.translation() {
                    self.out.line(&format!(
                        "float2 inputs:translation = {}",
                        floats(&translation)
                    ));
                }
                self.out.line("float2 outputs:result");
                self.out.close();
                st = format!("{path}/{name}.outputs:result");
            }
            let name = format!("Texture_{input}");
            self.prim_head("def Shader", &name, &[]);
            self.out.open();
            self.out.line("uniform token info:id = \"UsdUVTexture\"");
            self.out
                .line(&format!("asset inputs:file = {}", asset(&texture.file)));
            self.out.line(&format!("float2 inputs:st.connect = <{st}>"));
            if let Some(repeat) = texture.texture.mapping.repeat_u {
                self.out
                    .line(&format!("token inputs:wrapS = {}", quoted(wrap(repeat))));
            }
            if let Some(repeat) = texture.texture.mapping.repeat_v {
                self.out
                    .line(&format!("token inputs:wrapT = {}", quoted(wrap(repeat))));
            }
            let (kind, output) = match texture.slot.kind {
                SlotKind::Color => ("color3f", "rgb".to_owned()),
                SlotKind::Normal => {
                    self.out.line("token inputs:sourceColorSpace = \"raw\"");
                    self.out.line("float4 inputs:scale = (2, 2, 2, 1)");
                    self.out.line("float4 inputs:bias = (-1, -1, -1, 0)");
                    ("normal3f", "rgb".to_owned())
                }
                SlotKind::Scalar => {
                    self.out.line("token inputs:sourceColorSpace = \"raw\"");
                    ("float", texture.channel.to_string())
                }
            };
            let output_type = if output == "rgb" { "float3" } else { "float" };
            self.out.line(&format!("{output_type} outputs:{output}"));
            self.out.close();
            connections.push((
                kind.to_owned(),
                format!("{input}.connect"),
                format!("<{path}/{name}.outputs:{output}>"),
            ));
        }
        connections
    }

    pub(super) fn materialx_textures(
        &mut self,
        planned: &[Planned<'_>],
        path: &str,
        column: usize,
    ) -> Vec<(String, String, String)> {
        let mut readers = BTreeSet::new();
        let mut connections = Vec::new();
        for texture in planned {
            let input = texture.slot.names[column];
            if input.is_empty() {
                continue;
            }
            let coordinates = texture.coordinates();
            let reader = format!("Geomprop_{}", identifier(&coordinates));
            if readers.insert(reader.clone()) {
                self.prim_head("def Shader", &reader, &[]);
                self.out.open();
                self.out
                    .line("uniform token info:id = \"ND_geompropvalue_vector2\"");
                self.out.line(&format!(
                    "string inputs:geomprop = {}",
                    quoted(&coordinates)
                ));
                self.out.line("float2 outputs:out");
                self.out.close();
            }
            let (image_type, out_type) = match (texture.slot.kind, texture.channel) {
                (SlotKind::Color, _) => ("color3", "color3f"),
                (SlotKind::Normal, _) => ("vector3", "vector3f"),
                (SlotKind::Scalar, 'r') => ("float", "float"),
                (SlotKind::Scalar, _) => ("color4", "color4f"),
            };
            let mapping = &texture.texture.mapping;
            let preview = texture.input();
            let mut texcoord = format!("{path}/{reader}.outputs:out");
            for (step, node, input, value) in texture.materialx_transform().into_iter().flatten() {
                let name = format!("{step}_{preview}");
                self.prim_head("def Shader", &name, &[]);
                self.out.open();
                self.out
                    .line(&format!("uniform token info:id = \"ND_{node}_vector2\""));
                self.out
                    .line(&format!("float2 inputs:{input}.connect = <{texcoord}>"));
                self.out.line(&value);
                self.out.line("float2 outputs:out");
                self.out.close();
                texcoord = format!("{path}/{name}.outputs:out");
            }
            let image = format!("Image_{preview}");
            self.prim_head("def Shader", &image, &[]);
            self.out.open();
            self.out.line(&format!(
                "uniform token info:id = \"ND_image_{image_type}\""
            ));
            self.out
                .line(&format!("asset inputs:file = {}", asset(&texture.file)));
            self.out
                .line(&format!("float2 inputs:texcoord.connect = <{texcoord}>"));
            for (input, repeat) in [
                ("uaddressmode", mapping.repeat_u),
                ("vaddressmode", mapping.repeat_v),
            ] {
                if let Some(repeat) = repeat {
                    self.out.line(&format!(
                        "string inputs:{input} = {}",
                        quoted(address(repeat))
                    ));
                }
            }
            self.out.line(&format!("{out_type} outputs:out"));
            self.out.close();
            let mut source = format!("{path}/{image}.outputs:out");
            let kind = match texture.slot.kind {
                SlotKind::Color => "color3f",
                SlotKind::Normal => {
                    let name = format!("NormalMap_{preview}");
                    self.prim_head("def Shader", &name, &[]);
                    self.out.open();
                    self.out
                        .line("uniform token info:id = \"ND_normalmap_vector2\"");
                    self.out
                        .line(&format!("vector3f inputs:in.connect = <{source}>"));
                    if let Some(scale) = texture
                        .texture
                        .bump
                        .as_ref()
                        .and_then(|bump| bump.normal_scale)
                        .filter(|scale| scale.get() != 1.0)
                    {
                        self.out.line(&format!(
                            "float inputs:scale = {}",
                            float(normalize_zero(scale.get()))
                        ));
                    }
                    self.out.line("vector3f outputs:out");
                    self.out.close();
                    source = format!("{path}/{name}.outputs:out");
                    "vector3f"
                }
                SlotKind::Scalar => {
                    if texture.channel != 'r' {
                        let index = match texture.channel {
                            'g' => 1,
                            'b' => 2,
                            _ => 3,
                        };
                        let name = format!("Extract_{preview}");
                        self.prim_head("def Shader", &name, &[]);
                        self.out.open();
                        self.out
                            .line("uniform token info:id = \"ND_extract_color4\"");
                        self.out
                            .line(&format!("color4f inputs:in.connect = <{source}>"));
                        self.out.line(&format!("int inputs:index = {index}"));
                        self.out.line("float outputs:out");
                        self.out.close();
                        source = format!("{path}/{name}.outputs:out");
                    }
                    "float"
                }
            };
            connections.push((
                kind.to_owned(),
                format!("{input}.connect"),
                format!("<{source}>"),
            ));
        }
        connections
    }

    pub(super) fn omni_pbr_textures(
        planned: &[Planned<'_>],
    ) -> (Vec<(String, String, String)>, bool) {
        let mut out = Vec::new();
        let mut mapped = Vec::new();
        for texture in planned {
            let input = texture.slot.names[3];
            if !input.is_empty() {
                out.push(("asset".to_owned(), input.to_owned(), asset(&texture.file)));
                mapped.push(texture);
            }
        }
        let transform = |texture: &Planned<'_>| {
            (
                texture.scale().unwrap_or([1.0, 1.0]),
                texture.translation().unwrap_or([0.0, 0.0]),
                texture.rotation().unwrap_or(0.0),
            )
        };
        let mut reduced = false;
        if let Some(texture) = mapped.iter().find(|texture| texture.transformed()) {
            let shared = transform(texture);
            reduced = mapped.iter().any(|other| transform(other) != shared);
            out.extend(
                [
                    texture
                        .scale()
                        .map(|scale| ("float2", "texture_scale", floats(&scale))),
                    texture
                        .translation()
                        .map(|translation| ("float2", "texture_translate", floats(&translation))),
                    texture
                        .rotation()
                        .map(|rotation| ("float", "texture_rotate", float(rotation))),
                ]
                .into_iter()
                .flatten()
                .map(|(kind, input, value)| (kind.to_owned(), input.to_owned(), value)),
            );
        }
        (out, reduced)
    }
}
