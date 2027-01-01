// SPDX-License-Identifier: Apache-2.0
//! Material binding and the surface shaders of the universal, `MaterialX`,
//! and MDL render contexts (spec §15).

use crate::schema::texture::{SlotKind, Texture};
use crate::schema::{attribute, token, Issues};
use crate::stage::{Prim, Stage};

const BINDING: &str = "material:binding";
pub(crate) const PREVIEW_SURFACE: &str = "UsdPreviewSurface";
pub(crate) const OPEN_PBR_SURFACE: &str = "ND_open_pbr_surface_surfaceshader";
/// The surface shaders whose inputs the model reads, by `info:id`
/// (spec §15.3, §15.4).
pub(crate) const SURFACE_IDS: &[&str] = &[
    PREVIEW_SURFACE,
    OPEN_PBR_SURFACE,
    "ND_standard_surface_surfaceshader",
    "ND_standard_surface_surfaceshader_100",
    "ND_UsdPreviewSurface_surfaceshader",
];
/// The `MaterialX` surface shaders whose inputs the model reads.
pub(crate) const MATERIALX_SURFACES: &[&str] = &[
    OPEN_PBR_SURFACE,
    "ND_standard_surface_surfaceshader",
    "ND_standard_surface_surfaceshader_100",
    "ND_UsdPreviewSurface_surfaceshader",
];
/// The MDL materials whose inputs the model reads, by subidentifier
/// (spec §15.5).
pub(crate) const MDL_SURFACES: &[&str] = &["OmniPBR", "OmniPBR_ClearCoat"];
/// Inputs that mark another MDL material as one with the `OmniPBR`
/// parameters, such as a preset of an MDL material library (spec §15.5).
pub(crate) const OMNI_PBR_INPUTS: &[&str] = &[
    "diffuse_color_constant",
    "diffuse_tint",
    "diffuse_texture",
    "reflection_roughness_constant",
    "metallic_constant",
];
const SURFACE_OUTPUTS: &[&str] = &[
    "outputs:mtlx:surface",
    "outputs:surface",
    "outputs:mdl:surface",
];
// resource-cap: MAX_CONNECTION_HOPS = 4
pub(super) const MAX_CONNECTION_HOPS: usize = 16;

/// Where the connections of a property end (spec §6.2.2).
pub(super) enum Source<'s, 'l> {
    /// A property with no connection.
    Property(&'s Prim<'l>, String),
    /// An output of a `Shader` prim, and the property that connects to it.
    Output {
        shader: &'s Prim<'l>,
        output: String,
        input: (&'s Prim<'l>, String),
    },
    /// A connection names no property of the stage.
    Missing,
    /// The connections do not end within [`MAX_CONNECTION_HOPS`].
    Endless,
}

pub(super) fn source<'s, 'l>(
    stage: &'s Stage<'l>,
    prim: &'s Prim<'l>,
    name: &str,
) -> Source<'s, 'l> {
    let (mut owner, mut property) = (prim, name.to_owned());
    for _ in 0..MAX_CONNECTION_HOPS {
        let Some(target) = owner.connections(&property).into_iter().next() else {
            return Source::Property(owner, property);
        };
        let Some((next, next_property)) = stage.find_property(&target) else {
            return Source::Missing;
        };
        let next_property = next_property.to_owned();
        if next_property.starts_with("outputs:") && next.type_name() == Some("Shader") {
            return Source::Output {
                shader: next,
                output: next_property,
                input: (owner, property),
            };
        }
        (owner, property) = (next, next_property);
    }
    Source::Endless
}

pub(crate) fn family(shader: &str) -> Option<usize> {
    match shader {
        "UsdPreviewSurface" | "ND_UsdPreviewSurface_surfaceshader" => Some(0),
        "ND_open_pbr_surface_surfaceshader" => Some(1),
        "ND_standard_surface_surfaceshader" | "ND_standard_surface_surfaceshader_100" => Some(2),
        shader if MDL_SURFACES.contains(&shader) => Some(3),
        _ => None,
    }
}

pub(crate) struct TextureSlot {
    pub(crate) names: [&'static str; 4],
    pub(crate) kind: SlotKind,
}

/// The surface inputs that a texture can drive (spec §15.6).
pub(crate) const TEXTURE_SLOTS: &[TextureSlot] = &[
    TextureSlot {
        names: [
            "diffuseColor",
            "base_color",
            "base_color",
            "diffuse_texture",
        ],
        kind: SlotKind::Color,
    },
    TextureSlot {
        names: [
            "emissiveColor",
            "emission_color",
            "emission_color",
            "emissive_color_texture",
        ],
        kind: SlotKind::Color,
    },
    TextureSlot {
        names: [
            "metallic",
            "base_metalness",
            "metalness",
            "metallic_texture",
        ],
        kind: SlotKind::Scalar,
    },
    TextureSlot {
        names: [
            "roughness",
            "specular_roughness",
            "specular_roughness",
            "reflectionroughness_texture",
        ],
        kind: SlotKind::Scalar,
    },
    TextureSlot {
        names: ["opacity", "geometry_opacity", "opacity", "opacity_texture"],
        kind: SlotKind::Scalar,
    },
    TextureSlot {
        names: ["normal", "geometry_normal", "normal", "normalmap_texture"],
        kind: SlotKind::Normal,
    },
    TextureSlot {
        names: ["occlusion", "", "", ""],
        kind: SlotKind::Scalar,
    },
    TextureSlot {
        names: ["clearcoat", "coat_weight", "coat", ""],
        kind: SlotKind::Scalar,
    },
    TextureSlot {
        names: ["clearcoatRoughness", "coat_roughness", "coat_roughness", ""],
        kind: SlotKind::Scalar,
    },
    TextureSlot {
        names: ["specularColor", "specular_color", "specular_color", ""],
        kind: SlotKind::Color,
    },
];

pub(crate) fn texture_slot(column: usize, input: &str) -> Option<&'static TextureSlot> {
    TEXTURE_SLOTS
        .iter()
        .find(|slot| !slot.names[column].is_empty() && slot.names[column] == input)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SlotTexture {
    pub(crate) slot: &'static str,
    pub(crate) kind: SlotKind,
    pub(crate) texture: Texture,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceShader {
    pub(crate) material: String,
    pub(crate) name: String,
    pub(crate) shader: String,
    pub(crate) inputs: Vec<(String, Vec<f64>)>,
    pub(crate) base_color_unsupported: bool,
    pub(crate) connected: Vec<String>,
    pub(crate) textures: Vec<SlotTexture>,
    pub(crate) column: Option<usize>,
    pub(crate) module: Option<(String, Option<usize>)>,
}

impl SurfaceShader {
    pub(crate) fn input(&self, name: &str) -> Option<&[f64]> {
        self.inputs
            .iter()
            .find(|(input, _)| input == name)
            .map(|(_, value)| value.as_slice())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Bound {
    Surface(SurfaceShader),
    Other(String),
}

pub(crate) const BIND_STRENGTH: &[(&str, bool)] = &[
    ("weakerThanDescendants", false),
    ("strongerThanDescendants", true),
];

fn is_stronger(prim: &Prim<'_>, name: &str) -> bool {
    prim.relationship_metadata_text(name, "bindMaterialAs")
        .and_then(|stated| {
            crate::schema::choose(stated, "bindMaterialAs", BIND_STRENGTH, &mut Vec::new())
        })
        .unwrap_or(false)
}

pub(crate) fn direct_binding(prim: &Prim<'_>) -> Option<(String, bool)> {
    ["material:binding:preview", BINDING]
        .into_iter()
        .find_map(|name| {
            let target = prim.relationship_targets(name).into_iter().next()?;
            Some((target, is_stronger(prim, name)))
        })
}

pub(crate) fn states_preview(prim: &Prim<'_>) -> bool {
    !prim
        .relationship_targets("material:binding:preview")
        .is_empty()
}

pub(crate) fn inherited_preview(
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    root: Option<usize>,
) -> Option<(String, String)> {
    let mut selected = None;
    let mut parent = prim.parent;
    while let Some(index) = parent.filter(|index| Some(*index) != root) {
        let ancestor = stage.prims.get(index)?;
        let name = "material:binding:preview";
        if let Some(target) = ancestor.relationship_targets(name).into_iter().next() {
            let outer = is_stronger(ancestor, name);
            if selected.is_none() || outer {
                selected = Some((target, ancestor.path.clone()));
            }
        }
        parent = ancestor.parent;
    }
    selected
}

pub(crate) fn material(stage: &Stage<'_>, path: &str, issues: &mut Issues) -> Bound {
    let Some(material) = stage.find(path) else {
        return Bound::Other(path.to_owned());
    };
    let mut found: Vec<(&Prim<'_>, Identified)> = Vec::new();
    for output in SURFACE_OUTPUTS {
        let shader = match source(stage, material, output) {
            Source::Output { shader, .. } => shader,
            // A shader prim that states no type.
            Source::Property(owner, _) if owner.path != material.path => owner,
            _ => continue,
        };
        if let Some(identified) = shader_id(shader, issues) {
            if !found.iter().any(|(_, known)| known.id == identified.id) {
                found.push((shader, identified));
            }
        }
    }
    let mut shaders = found.into_iter();
    let Some((shader, own)) = shaders.next() else {
        return Bound::Other(path.to_owned());
    };
    let mut surface = SurfaceShader {
        material: path.to_owned(),
        name: material.display_name().to_owned(),
        shader: own.id.clone(),
        inputs: Vec::new(),
        base_color_unsupported: false,
        connected: Vec::new(),
        textures: Vec::new(),
        column: own.column,
        module: own.module.clone(),
    };
    read_inputs(stage, shader, &own, "", &mut surface, issues);
    for (shader, identified) in shaders {
        if surface.module.is_none() {
            surface.module.clone_from(&identified.module);
        }
        let prefix = format!("{}/", identified.id);
        read_inputs(stage, shader, &identified, &prefix, &mut surface, issues);
    }
    Bound::Surface(surface)
}

fn read_inputs(
    stage: &Stage<'_>,
    shader: &Prim<'_>,
    identified: &Identified,
    prefix: &str,
    surface: &mut SurfaceShader,
    issues: &mut Issues,
) {
    let (id, column) = (identified.id.as_str(), identified.column);
    for name in shader.property_names() {
        let Some(input) = name.strip_prefix("inputs:") else {
            continue;
        };
        let slot = column.and_then(|column| texture_slot(column, input));
        if column == Some(3) {
            if let Some(slot) = slot {
                if let Some(texture) =
                    crate::schema::texture::omni_pbr(stage, shader, name, id, issues)
                {
                    add_texture(surface, slot, texture);
                    continue;
                }
            }
        }
        let color_input = matches!(
            input,
            "base_color" | "diffuseColor" | "diffuse_tint" | "diffuse_color_constant"
        );
        let mut unsupported = false;
        let value = input_value(stage, shader, name, color_input, &mut unsupported, issues);
        surface.base_color_unsupported |= prefix.is_empty() && unsupported;
        match value {
            InputValue::Constant(value) => {
                surface.inputs.push((format!("{prefix}{input}"), value));
            }
            InputValue::Connected(fallback) => {
                if let Some(value) = fallback {
                    surface.inputs.push((format!("{prefix}{input}"), value));
                }
                let texture = slot
                    .and_then(|_| crate::schema::texture::connected(stage, shader, name, issues));
                match (slot, texture) {
                    (Some(slot), Some(texture)) => add_texture(surface, slot, texture),
                    _ => surface.connected.push(format!("{prefix}{input}")),
                }
            }
            InputValue::None => {}
        }
    }
}

fn add_texture(surface: &mut SurfaceShader, slot: &TextureSlot, texture: Texture) {
    let name = slot.names[0];
    if !surface
        .textures
        .iter()
        .any(|known| known.slot == name && known.texture.file == texture.file)
    {
        surface.textures.push(SlotTexture {
            slot: name,
            kind: slot.kind,
            texture,
        });
    }
}

struct Identified {
    id: String,
    column: Option<usize>,
    module: Option<(String, Option<usize>)>,
}

fn shader_id(shader: &Prim<'_>, issues: &mut Issues) -> Option<Identified> {
    if let Some(id) = token(shader, "info:id", issues) {
        return SURFACE_IDS.contains(&id.as_str()).then(|| Identified {
            column: family(&id),
            id,
            module: None,
        });
    }
    let module = attribute(shader, "info:mdl:sourceAsset", issues)
        .and_then(|asset| asset.texts()?.first().cloned())
        .filter(|path| !path.is_empty());
    let id = token(shader, "info:mdl:sourceAsset:subIdentifier", issues).or_else(|| {
        let path = module.as_deref()?;
        Some(path.rsplit('/').next()?.strip_suffix(".mdl")?.to_owned())
    })?;
    let omni_pbr = MDL_SURFACES.contains(&id.as_str())
        || shader.property_names().into_iter().any(|name| {
            name.strip_prefix("inputs:")
                .is_some_and(|input| OMNI_PBR_INPUTS.contains(&input))
        });
    Some(Identified {
        id,
        column: omni_pbr.then_some(3),
        module: module.map(|path| (path, shader.attribute_layer("info:mdl:sourceAsset"))),
    })
}

enum InputValue {
    Constant(Vec<f64>),
    Connected(Option<Vec<f64>>),
    None,
}

fn input_value(
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    name: &str,
    color_input: bool,
    unsupported: &mut bool,
    issues: &mut Issues,
) -> InputValue {
    let mut numeric = |owner: &Prim<'_>, property: &str, issues: &mut Issues| {
        let value = attribute(owner, property, issues)?;
        let space = color_input.then(|| crate::schema::color_space(stage, owner, property, issues));
        *unsupported |= space == Some(crate::color::ColorSpace::Unsupported);
        let mut numbers = value.numbers().or_else(|| {
            value.bools().map(|flags| {
                flags
                    .iter()
                    .map(|flag| f64::from(u8::from(*flag)))
                    .collect()
            })
        })?;
        if space == Some(crate::color::ColorSpace::Srgb) && numbers.len() == 3 {
            issues.note_clamped(&format!("{}.{property}", owner.path), &numbers);
            let rgb = [numbers[0], numbers[1], numbers[2]]
                .map(|v| f64::from(crate::text::value::round_f32(v.clamp(0.0, 1.0))));
            numbers = rgb.map(crate::color::decode).to_vec();
        }
        Some(numbers)
    };
    match source(stage, prim, name) {
        Source::Property(owner, property) => {
            numeric(owner, &property, issues).map_or(InputValue::None, InputValue::Constant)
        }
        Source::Output {
            input: (owner, property),
            ..
        } => InputValue::Connected(numeric(owner, &property, issues)),
        Source::Missing => InputValue::None,
        Source::Endless => InputValue::Connected(None),
    }
}

#[cfg(test)]
mod tests;
