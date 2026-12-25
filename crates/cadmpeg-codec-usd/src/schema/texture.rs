// SPDX-License-Identifier: Apache-2.0
//! The image textures that drive surface shader inputs (spec §15.6): the
//! `UsdUVTexture` network of the universal render context, the `MaterialX`
//! image nodes, and the texture inputs of an `OmniPBR` material.

use cadmpeg_ir::math::portable::Portable;

use crate::schema::{attribute, Issues};
use crate::stage::{Prim, Stage};

/// Longest chain of connections followed from a shader input to its
/// texture, its coordinates, or a value.
// resource-cap: MAX_NETWORK_HOPS = 4
const MAX_NETWORK_HOPS: usize = 16;

/// What a texture slot receives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotKind {
    Color,
    Scalar,
    Normal,
}

/// The map `translation + R(rotation) · (scale ⊙ uv)` of texture
/// coordinates (spec §15.6), with the rotation counterclockwise in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Transform2d {
    pub(crate) scale: [f64; 2],
    pub(crate) rotation: f64,
    pub(crate) translation: [f64; 2],
}

impl Transform2d {
    const IDENTITY: Self = Self {
        scale: [1.0, 1.0],
        rotation: 0.0,
        translation: [0.0, 0.0],
    };

    fn apply(&self, uv: [f64; 2]) -> [f64; 2] {
        let [u, v] = [self.scale[0] * uv[0], self.scale[1] * uv[1]];
        let (sin, cos) = self.rotation.to_radians().portable_sin_cos();
        [
            self.translation[0] + cos * u - sin * v,
            self.translation[1] + sin * u + cos * v,
        ]
    }

    /// The map that applies `inner` and then `self`, and whether it is exact.
    /// A rotation between two scales shears the image unless it is a whole
    /// number of quarter turns or the outer scale has one size. The result
    /// then keeps the image of the first axis and the area.
    fn after(&self, inner: &Self) -> (Self, bool) {
        if *self == Self::IDENTITY {
            return (*inner, true);
        }
        if *inner == Self::IDENTITY {
            return (*self, true);
        }
        let translation = self.apply(inner.translation);
        let [outer, scale] = [self.scale, inner.scale];
        let quarters = inner.rotation / 90.0;
        let (rotation, scale, exact) = if quarters % 2.0 == 0.0 || outer[0] == outer[1] {
            (
                self.rotation + inner.rotation,
                [outer[0] * scale[0], outer[1] * scale[1]],
                true,
            )
        } else if quarters % 1.0 == 0.0 {
            (
                self.rotation + inner.rotation,
                [outer[1] * scale[0], outer[0] * scale[1]],
                true,
            )
        } else if outer[0] == -outer[1] {
            // A reflection turns the inner rotation around.
            (
                self.rotation - inner.rotation,
                [outer[0] * scale[0], outer[1] * scale[1]],
                true,
            )
        } else {
            let (sin, cos) = inner.rotation.to_radians().portable_sin_cos();
            let first = [outer[0] * cos, outer[1] * sin];
            let stretch = first[0].portable_hypot(first[1]);
            let area = outer[0] * outer[1];
            (
                self.rotation + first[1].portable_atan2(first[0]).to_degrees(),
                [
                    stretch * scale[0],
                    if stretch == 0.0 {
                        0.0
                    } else {
                        area / stretch * scale[1]
                    },
                ],
                false,
            )
        };
        (
            Self {
                scale,
                rotation,
                translation,
            },
            exact,
        )
    }
}

/// An image texture that drives one surface input.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Texture {
    /// The node that reads the image: `UsdUVTexture`, a `MaterialX` node
    /// id, or the `OmniPBR` subidentifier.
    pub(crate) node: String,
    /// The authored image asset path.
    pub(crate) file: String,
    /// The layer that authored the asset path.
    pub(crate) layer: Option<usize>,
    /// The channel a scalar input reads: `r`, `g`, `b`, or `a`.
    pub(crate) channel: Option<char>,
    /// The texture-coordinate primvar, without the `primvars:` namespace.
    pub(crate) coordinates: Option<String>,
    pub(crate) transform: Transform2d,
    /// Whether `transform` and `coordinates` state all that the coordinate
    /// network does.
    pub(crate) mapped: bool,
    /// Whether the image repeats along `u` and along `v`.
    pub(crate) repeat: [bool; 2],
}

impl Texture {
    fn new(node: String, file: String, layer: Option<usize>) -> Self {
        Self {
            node,
            file,
            layer,
            channel: None,
            coordinates: None,
            transform: Transform2d::IDENTITY,
            mapped: true,
            repeat: [true, true],
        }
    }
}

/// The `info:id` of a shader prim.
fn shader_id(prim: &Prim<'_>, issues: &mut Issues) -> Option<String> {
    crate::schema::token(prim, "info:id", issues)
}

/// The output that input `name` of `prim` connects to: the shader prim and
/// the output name, after connections to interface inputs.
fn source<'s, 'l>(
    stage: &'s Stage<'l>,
    prim: &'s Prim<'l>,
    name: &str,
) -> Option<(&'s Prim<'l>, String)> {
    let (mut owner, mut property) = (prim, name.to_owned());
    for _ in 0..MAX_NETWORK_HOPS {
        let target = owner.connections(&property).into_iter().next()?;
        let (next, next_property) = stage.find_property(&target)?;
        if next_property.starts_with("outputs:") && next.type_name() == Some("Shader") {
            return Some((next, next_property.to_owned()));
        }
        (owner, property) = (next, next_property.to_owned());
    }
    None
}

/// The value of input `name` of `prim`, or of the interface input it
/// connects to, with the layer of the value.
fn value(
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
) -> Option<(crate::text::value::Typed, Option<usize>)> {
    let (mut owner, mut property) = (prim, name.to_owned());
    for _ in 0..MAX_NETWORK_HOPS {
        match owner.connections(&property).into_iter().next() {
            None => {
                let value = attribute(owner, &property, issues)?;
                return Some((value, owner.attribute_layer(&property)));
            }
            Some(target) => {
                let (next, next_property) = stage.find_property(&target)?;
                (owner, property) = (next, next_property.to_owned());
            }
        }
    }
    None
}

fn text(stage: &Stage<'_>, prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<String> {
    let (value, _) = value(stage, prim, name, issues)?;
    value.texts()?.first().cloned()
}

fn asset(
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
) -> Option<(String, Option<usize>)> {
    let (value, layer) = value(stage, prim, name, issues)?;
    let path = value.texts()?.first()?.clone();
    (!path.is_empty()).then_some((path, layer))
}

fn reals<const N: usize>(
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
) -> Option<[f64; N]> {
    let (value, _) = value(stage, prim, name, issues)?;
    value.numbers()?.try_into().ok()
}

/// Whether a wrap mode token repeats the image.
fn repeats(mode: Option<&str>) -> bool {
    !matches!(mode, Some("clamp" | "black" | "constant"))
}

/// The channel an output name reads, for an output of one channel.
fn channel(output: &str) -> Option<char> {
    match output.strip_prefix("outputs:")? {
        "r" => Some('r'),
        "g" => Some('g'),
        "b" => Some('b'),
        "a" => Some('a'),
        _ => None,
    }
}

/// The texture that drives input `name` of `shader`, or `None` when the
/// input does not connect to an image.
pub(crate) fn connected(
    stage: &Stage<'_>,
    shader: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
) -> Option<Texture> {
    let (mut node, mut output) = source(stage, shader, name)?;
    let mut extracted = None;
    for _ in 0..MAX_NETWORK_HOPS {
        let id = shader_id(node, issues)?;
        if id.starts_with("ND_normalmap") {
            (node, output) = source(stage, node, "inputs:in")?;
        } else if id.starts_with("ND_extract_") {
            let index = reals::<1>(stage, node, "inputs:index", issues).map_or(0.0, |[i]| i);
            extracted = ['r', 'g', 'b', 'a']
                .into_iter()
                .zip([0.0, 1.0, 2.0, 3.0])
                .find_map(|(channel, at)| (at == index).then_some(channel));
            (node, output) = source(stage, node, "inputs:in")?;
        } else {
            break;
        }
    }
    let id = shader_id(node, issues)?;
    if id == "UsdUVTexture" {
        let (file, layer) = asset(stage, node, "inputs:file", issues)?;
        let mut texture = Texture::new(id, file, layer);
        texture.channel = channel(&output);
        texture.repeat = [
            repeats(text(stage, node, "inputs:wrapS", issues).as_deref()),
            repeats(text(stage, node, "inputs:wrapT", issues).as_deref()),
        ];
        coordinates(stage, node, "inputs:st", &mut texture, issues);
        return Some(texture);
    }
    if id.starts_with("ND_image_") || id.starts_with("ND_tiledimage_") {
        let (file, layer) = asset(stage, node, "inputs:file", issues)?;
        let tiled = id.starts_with("ND_tiledimage_");
        let mut texture = Texture::new(id, file, layer);
        texture.channel = extracted;
        texture.repeat = [
            repeats(text(stage, node, "inputs:uaddressmode", issues).as_deref()),
            repeats(text(stage, node, "inputs:vaddressmode", issues).as_deref()),
        ];
        if tiled {
            if let Some(scale) = reals(stage, node, "inputs:uvtiling", issues) {
                texture.transform.scale = scale;
            }
            if let Some([u, v]) = reals(stage, node, "inputs:uvoffset", issues) {
                texture.transform.translation = [0.0 - u, 0.0 - v];
            }
        }
        coordinates(stage, node, "inputs:texcoord", &mut texture, issues);
        return Some(texture);
    }
    None
}

/// The connected input of a node that adds or multiplies two vectors, with
/// the value of the other input, or `unauthored` where the node does not state
/// that input.
fn operand(
    stage: &Stage<'_>,
    node: &Prim<'_>,
    unauthored: f64,
    issues: &mut Issues,
) -> Option<(&'static str, [f64; 2])> {
    let (connected, stated) = if source(stage, node, "inputs:in1").is_some() {
        ("inputs:in1", "inputs:in2")
    } else {
        ("inputs:in2", "inputs:in1")
    };
    if !node.has_attribute(stated) {
        return Some((connected, [unauthored; 2]));
    }
    Some((connected, reals(stage, node, stated, issues)?))
}

/// The transform of a node of a coordinate network and the input that it
/// transforms, or `None` for another node.
fn transform(
    stage: &Stage<'_>,
    node: &Prim<'_>,
    id: &str,
    issues: &mut Issues,
) -> Option<(Transform2d, &'static str)> {
    let mut transform = Transform2d::IDENTITY;
    let input = match id {
        "UsdTransform2d" => {
            if let Some(scale) = reals(stage, node, "inputs:scale", issues) {
                transform.scale = scale;
            }
            if let Some([rotation]) = reals(stage, node, "inputs:rotation", issues) {
                transform.rotation = rotation;
            }
            if let Some(translation) = reals(stage, node, "inputs:translation", issues) {
                transform.translation = translation;
            }
            "inputs:in"
        }
        "ND_multiply_vector2" => {
            let (input, scale) = operand(stage, node, 1.0, issues)?;
            transform.scale = scale;
            input
        }
        "ND_add_vector2" => {
            let (input, translation) = operand(stage, node, 0.0, issues)?;
            transform.translation = translation;
            input
        }
        "ND_rotate2d_vector2" => {
            if let Some([amount]) = reals(stage, node, "inputs:amount", issues) {
                transform.rotation = 0.0 - amount;
            }
            "inputs:in"
        }
        _ => return None,
    };
    Some((transform, input))
}

/// Reads the coordinate network of input `name` of image node `node` into
/// `texture`: transform nodes, then a primvar reader.
fn coordinates(
    stage: &Stage<'_>,
    node: &Prim<'_>,
    name: &str,
    texture: &mut Texture,
    issues: &mut Issues,
) {
    let Some((mut reader, _)) = source(stage, node, name) else {
        return;
    };
    for _ in 0..MAX_NETWORK_HOPS {
        let Some(id) = shader_id(reader, issues) else {
            return;
        };
        match id.as_str() {
            "UsdPrimvarReader_float2" => {
                texture.coordinates = text(stage, reader, "inputs:varname", issues);
                return;
            }
            "ND_geompropvalue_vector2" => {
                texture.coordinates = text(stage, reader, "inputs:geomprop", issues);
                return;
            }
            "ND_texcoord_vector2" => {
                let index = reals::<1>(stage, reader, "inputs:index", issues).map_or(0.0, |[i]| i);
                texture.coordinates = Some(if index == 0.0 {
                    "st".to_owned()
                } else {
                    format!("st{index}")
                });
                return;
            }
            other => {
                let Some((inner, input)) = transform(stage, reader, other, issues) else {
                    break;
                };
                let (transform, exact) = texture.transform.after(&inner);
                texture.transform = transform;
                texture.mapped &= exact;
                let Some((next, _)) = source(stage, reader, input) else {
                    return;
                };
                reader = next;
            }
        }
    }
    texture.mapped = false;
}

/// The texture of `OmniPBR` input `name`, an asset input, with the
/// material's texture transform.
pub(crate) fn omni_pbr(
    stage: &Stage<'_>,
    shader: &Prim<'_>,
    name: &str,
    node: &str,
    issues: &mut Issues,
) -> Option<Texture> {
    let (file, layer) = asset(stage, shader, name, issues)?;
    let mut texture = Texture::new(node.to_owned(), file, layer);
    if let Some(scale) = reals(stage, shader, "inputs:texture_scale", issues) {
        texture.transform.scale = scale;
    }
    if let Some(translation) = reals(stage, shader, "inputs:texture_translate", issues) {
        texture.transform.translation = translation;
    }
    if let Some([rotation]) = reals(stage, shader, "inputs:texture_rotate", issues) {
        texture.transform.rotation = rotation;
    }
    Some(texture)
}

#[cfg(test)]
mod tests;
