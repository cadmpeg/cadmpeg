// SPDX-License-Identifier: Apache-2.0
//! The image textures that drive surface shader inputs (spec §15.6): the
//! `UsdUVTexture` network of the universal render context, the `MaterialX`
//! image nodes, and the texture inputs of an `OmniPBR` material.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::portable::Portable;

use crate::schema::shading::{source, Source, MAX_CONNECTION_HOPS};
use crate::schema::{attribute, Issues};
use crate::stage::{Prim, Stage};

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
            (
                self.rotation - inner.rotation,
                [outer[0] * scale[0], outer[1] * scale[1]],
                true,
            )
        } else {
            let (sin, cos) = inner.rotation.to_radians().portable_sin_cos();
            let ([stretch, perp], angle, _) = cadmpeg_ir::appearance::decompose_uv_linear(
                [outer[0] * cos, outer[1] * sin],
                [-outer[0] * sin, outer[1] * cos],
                0.0,
            );
            (
                self.rotation + angle.to_degrees(),
                [stretch * scale[0], perp * scale[1]],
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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Texture {
    pub(crate) node: String,
    pub(crate) file: String,
    pub(crate) layer: Option<usize>,
    pub(crate) channel: Option<char>,
    pub(crate) coordinates: Option<String>,
    pub(crate) transform: Transform2d,
    pub(crate) mapped: bool,
    pub(crate) repeat: [bool; 2],
    unstated_wraps: Vec<String>,
    scale: [f64; 4],
    bias: [f64; 4],
    pub(crate) normal_scale: Option<f64>,
    normal_scale_unread: bool,
    scale_unread: bool,
    bias_unread: bool,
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
            unstated_wraps: Vec::new(),
            scale: [1.0; 4],
            bias: [0.0; 4],
            normal_scale: None,
            normal_scale_unread: false,
            scale_unread: false,
            bias_unread: false,
        }
    }

    /// Reads the wrap mode along each image axis. A texture states only
    /// whether the image repeats or its edge does.
    fn wrap(&mut self, stage: &Stage<'_>, node: &Prim<'_>, inputs: [&str; 2], issues: &mut Issues) {
        for (repeat, input) in self.repeat.iter_mut().zip(inputs) {
            let Some(mode) = text(stage, node, input, issues) else {
                continue;
            };
            *repeat = !matches!(mode.as_str(), "clamp" | "black" | "constant");
            if !matches!(mode.as_str(), "repeat" | "periodic" | "clamp") {
                self.unstated_wraps.push(format!("{input} ({mode})"));
            }
        }
    }

    /// The shader inputs whose effect on a `kind` input the texture does not
    /// state: a wrap mode, and a scale and bias of the texels.
    pub(crate) fn approximated(&self, kind: SlotKind) -> Vec<String> {
        let mut out = self.unstated_wraps.clone();
        let read = match self.channel {
            Some('g') => 1..2,
            Some('b') => 2..3,
            Some('a') => 3..4,
            None if kind != SlotKind::Scalar => 0..3,
            Some(_) | None => 0..1,
        };
        let (scale, bias) = (&self.scale[read.clone()], &self.bias[read]);
        let is = |values: &[f64], stated: f64| values.iter().all(|value| *value == stated);
        if self.normal_scale_unread
            || self.scale_unread
            || (kind != SlotKind::Normal && self.normal_scale.is_some())
        {
            out.push("inputs:scale".to_owned());
        }
        if self.bias_unread {
            out.push("inputs:bias".to_owned());
        }
        if kind == SlotKind::Normal && is(scale, 2.0) && is(bias, -1.0) {
            return out;
        }
        for (input, values, neutral, already_reported) in [
            (
                "inputs:scale",
                scale,
                1.0,
                self.normal_scale_unread || self.scale_unread,
            ),
            ("inputs:bias", bias, 0.0, self.bias_unread),
        ] {
            if !already_reported && !is(values, neutral) {
                out.push(input.to_owned());
            }
        }
        out
    }
}

fn shader_id(prim: &Prim<'_>, issues: &mut Issues) -> Option<String> {
    crate::schema::token(prim, "info:id", issues)
}

/// The `Shader` prim and its output that drive property `name` of `prim`.
fn driver<'s, 'l>(
    stage: &'s Stage<'l>,
    prim: &'s Prim<'l>,
    name: &str,
) -> Option<(&'s Prim<'l>, String)> {
    match source(stage, prim, name) {
        Source::Output { shader, output, .. } => Some((shader, output)),
        _ => None,
    }
}

fn value(
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
) -> Option<(crate::text::value::Typed, Option<usize>)> {
    let (owner, property) = match source(stage, prim, name) {
        Source::Property(owner, property) => (owner, property),
        Source::Output { shader, output, .. } => (shader, output),
        Source::Missing | Source::Endless => return None,
    };
    let value = attribute(owner, &property, issues)?;
    Some((value, owner.attribute_layer(&property)))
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

fn channel(output: &str) -> Option<char> {
    match output.strip_prefix("outputs:")? {
        "r" => Some('r'),
        "g" => Some('g'),
        "b" => Some('b'),
        "a" => Some('a'),
        _ => None,
    }
}

pub(crate) fn connected(
    stage: &Stage<'_>,
    shader: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
) -> Option<Texture> {
    let (mut node, mut output) = driver(stage, shader, name)?;
    let mut extracted = None;
    let mut normal_scale = None;
    let mut normal_scale_unread = false;
    for _ in 0..MAX_CONNECTION_HOPS {
        let id = shader_id(node, issues)?;
        if id.starts_with("ND_normalmap") {
            if let Some((value, _)) = value(stage, node, "inputs:scale", issues) {
                let scale = match value.numbers().as_deref() {
                    Some([s]) if s.is_finite() => Some(*s),
                    Some([x, y]) if x.is_finite() && x == y => Some(*x),
                    _ => None,
                };
                match scale.map(|s| normal_scale.unwrap_or(1.0) * s) {
                    Some(combined) if combined.is_finite() => {
                        normal_scale = (combined != 1.0).then_some(combined);
                    }
                    _ => normal_scale_unread = true,
                }
            } else if connected_unvalued(stage, node, "inputs:scale") {
                normal_scale_unread = true;
            }
            (node, output) = driver(stage, node, "inputs:in")?;
        } else if id.starts_with("ND_extract_") {
            let index = reals::<1>(stage, node, "inputs:index", issues).map_or(0.0, |[i]| i);
            extracted = ['r', 'g', 'b', 'a']
                .into_iter()
                .zip([0.0, 1.0, 2.0, 3.0])
                .find_map(|(channel, at)| (at == index).then_some(channel));
            (node, output) = driver(stage, node, "inputs:in")?;
        } else {
            break;
        }
    }
    let id = shader_id(node, issues)?;
    if matches!(
        id.as_str(),
        "UsdUVTexture" | "ND_UsdUVTexture" | "ND_UsdUVTexture_22" | "ND_UsdUVTexture_23"
    ) {
        let (file, layer) = asset(stage, node, "inputs:file", issues)?;
        let mut texture = Texture::new(id, file, layer);
        texture.channel = channel(&output).or(extracted);
        texture.normal_scale = normal_scale;
        texture.normal_scale_unread = normal_scale_unread;
        texture.wrap(stage, node, ["inputs:wrapS", "inputs:wrapT"], issues);
        if let Some(scale) = reals(stage, node, "inputs:scale", issues) {
            texture.scale = scale;
        } else if connected_unvalued(stage, node, "inputs:scale") {
            texture.scale_unread = true;
        }
        if let Some(bias) = reals(stage, node, "inputs:bias", issues) {
            texture.bias = bias;
        } else if connected_unvalued(stage, node, "inputs:bias") {
            texture.bias_unread = true;
        }
        coordinates(stage, node, "inputs:st", &mut texture, issues);
        return Some(texture);
    }
    if id.starts_with("ND_image_") || id.starts_with("ND_tiledimage_") {
        let (file, layer) = asset(stage, node, "inputs:file", issues)?;
        let tiled = id.starts_with("ND_tiledimage_");
        let mut texture = Texture::new(id, file, layer);
        texture.channel = extracted;
        texture.normal_scale = normal_scale;
        texture.normal_scale_unread = normal_scale_unread;
        texture.wrap(
            stage,
            node,
            ["inputs:uaddressmode", "inputs:vaddressmode"],
            issues,
        );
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

fn connected_unvalued(stage: &Stage<'_>, node: &Prim<'_>, name: &str) -> bool {
    matches!(
        source(stage, node, name),
        Source::Output { .. } | Source::Endless
    )
}

fn operand(
    stage: &Stage<'_>,
    node: &Prim<'_>,
    unauthored: f64,
    issues: &mut Issues,
) -> Option<(&'static str, [f64; 2])> {
    let (connected, stated) = if driver(stage, node, "inputs:in1").is_some() {
        ("inputs:in1", "inputs:in2")
    } else {
        ("inputs:in2", "inputs:in1")
    };
    if !node.has_attribute(stated) {
        return Some((connected, [unauthored; 2]));
    }
    Some((connected, reals(stage, node, stated, issues)?))
}

fn transform(
    stage: &Stage<'_>,
    node: &Prim<'_>,
    id: &str,
    issues: &mut Issues,
) -> Option<(Transform2d, bool, &'static str)> {
    let mut transform = Transform2d::IDENTITY;
    let mut exact = true;
    let input = match id {
        "UsdTransform2d" | "ND_UsdTransform2d" => {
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
        "ND_place2d_vector2" => {
            (transform, exact) = placed(stage, node, issues)?;
            "inputs:texcoord"
        }
        _ => return None,
    };
    Some((transform, exact, input))
}

/// The transform of a `MaterialX` `place2d` node, which divides by its scale
/// about its pivot. Reads no node whose scale has a zero.
fn placed(stage: &Stage<'_>, node: &Prim<'_>, issues: &mut Issues) -> Option<(Transform2d, bool)> {
    let mut pair = |name: &str, unauthored: f64| {
        reals::<2>(stage, node, name, issues).unwrap_or([unauthored; 2])
    };
    let pivot = pair("inputs:pivot", 0.0);
    let offset = pair("inputs:offset", 0.0);
    let scale = pair("inputs:scale", 1.0);
    if scale.contains(&0.0) {
        return None;
    }
    let [turn] = reals(stage, node, "inputs:rotate", issues).unwrap_or([0.0]);
    let [order] = reals(stage, node, "inputs:operationorder", issues).unwrap_or([0.0]);
    let scaling = Transform2d {
        scale: scale.map(|scale| 1.0 / scale),
        ..Transform2d::IDENTITY
    };
    let rotation = Transform2d {
        rotation: 0.0 - turn,
        ..Transform2d::IDENTITY
    };
    let shift = |by: [f64; 2]| Transform2d {
        translation: by,
        ..Transform2d::IDENTITY
    };
    let away = |by: [f64; 2]| shift(by.map(|value| 0.0 - value));
    let steps = if order == 0.0 {
        [scaling, rotation, away(offset)]
    } else {
        [away(offset), rotation, scaling]
    };
    let mut placed = (away(pivot), true);
    for step in steps.iter().chain([&shift(pivot)]) {
        let (next, exact) = step.after(&placed.0);
        placed = (next, placed.1 && exact);
    }
    Some(placed)
}

fn coordinates(
    stage: &Stage<'_>,
    node: &Prim<'_>,
    name: &str,
    texture: &mut Texture,
    issues: &mut Issues,
) {
    let Some((mut reader, _)) = driver(stage, node, name) else {
        return;
    };
    for _ in 0..MAX_CONNECTION_HOPS {
        let Some(id) = shader_id(reader, issues) else {
            return;
        };
        match id.as_str() {
            "UsdPrimvarReader_float2" | "ND_UsdPrimvarReader_vector2" => {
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
                let Some((inner, stated, input)) = transform(stage, reader, other, issues) else {
                    break;
                };
                let (transform, exact) = texture.transform.after(&inner);
                texture.transform = transform;
                texture.mapped &= exact && stated;
                let Some((next, _)) = driver(stage, reader, input) else {
                    return;
                };
                reader = next;
            }
        }
    }
    texture.mapped = false;
}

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
