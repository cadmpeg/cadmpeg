// SPDX-License-Identifier: Apache-2.0
//! The graphics tables of a file structure and the appearances their styles
//! describe. Every index counts from one and zero states none; a color index
//! counts color components, so entry `i` is `1 + 3 * i`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, TextureAssetId, TextureMap2d, TextureRef};
use cadmpeg_ir::assets::AssetId;
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::Fraction;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::PrcLossCode;
use crate::model::globals::{
    FileStructureGlobals, LinePattern, MaterialEntry, MaterialGeneric, RgbColor, Style,
};

use super::pictures::{check_and_embed_picture, PictureRequest, MAX_PICTURES_PER_FS};
use super::textures::build_texture_refs;
use crate::product::{Channels, StyleRef};

/// Maximum number of line-pattern dash lengths copied onto an appearance.
// resource-cap: MAX_LINE_PATTERN_ELEMENTS = 1
const MAX_LINE_PATTERN_ELEMENTS: usize = 64;

/// Maximum number of distinct deduplicated appearances emitted per stream.
// resource-cap: MAX_APPEARANCES = 1
const MAX_APPEARANCES: usize = 65_536;

/// One line pattern of the line pattern table.
#[derive(Debug, Clone, PartialEq)]
struct ResolvedLinePattern {
    lengths: Vec<f64>,
    start_offset: f64,
    is_real_length: bool,
}

/// The channels of one generic material.
#[derive(Debug, Clone, PartialEq)]
struct ResolvedMaterial {
    name: Option<String>,
    ambient: Option<[f64; 3]>,
    diffuse: Option<[f64; 3]>,
    emissive: Option<[f64; 3]>,
    specular: Option<[f64; 3]>,
    shininess: Option<f64>,
    ambient_alpha: f64,
    diffuse_alpha: f64,
    emissive_alpha: f64,
    specular_alpha: f64,
    alphas_given: bool,
}

/// One entry of the style table.
#[derive(Debug, Clone, PartialEq)]
struct ResolvedStyle {
    name: Option<String>,
    line_width: Option<f64>,
    line_pattern: Option<ResolvedLinePattern>,
    base_rgb: Option<[f64; 3]>,
    material: Option<ResolvedMaterial>,
    textures: Vec<TextureRef>,
    /// Opacity from the style's transparency byte: zero is invisible.
    opacity: Option<f64>,
    additional_params: [Option<u8>; 3],
}

/// The resolved style table of one file structure.
#[derive(Debug, Default)]
pub(super) struct GlobalsLook {
    styles: Vec<ResolvedStyle>,
}

impl GlobalsLook {
    fn style(&self, index: u32) -> Option<&ResolvedStyle> {
        self.styles
            .get(usize::try_from(index.checked_sub(1)?).ok()?)
    }
}

/// The color at `biased_index`: `1 + 3 * i` selects entry `i`.
fn resolve_color_table_entry(
    colors: &[RgbColor],
    biased_index: u32,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> Option<[f64; 3]> {
    if biased_index == 0 {
        return None;
    }
    let zero_based = biased_index.checked_sub(1)?;
    if !zero_based.is_multiple_of(3) {
        losses.push(PrcLossCode::StyleIndexUnresolved.note(format!(
            "{label} color index {biased_index} is not aligned to step-3 table layout"
        )));
        return None;
    }
    let idx = usize::try_from(zero_based / 3).ok()?;
    let Some(c) = colors.get(idx) else {
        losses.push(PrcLossCode::StyleIndexUnresolved.note(format!(
            "{label} color index {biased_index} (entry {idx}) exceeds table length {}",
            colors.len()
        )));
        return None;
    };
    if !c.r.is_finite() || !c.g.is_finite() || !c.b.is_finite() {
        losses.push(PrcLossCode::StyleIndexUnresolved.note(format!(
            "{label} color entry {idx} contains non-finite channel values"
        )));
        return None;
    }
    let stored = [c.r, c.g, c.b];
    if stored.iter().any(|v| !(0.0..=1.0).contains(v)) {
        losses.push(PrcLossCode::ColorOutOfRange.note(format!(
            "{label} color entry {idx} holds a channel outside 0 to 1, which is clamped"
        )));
    }
    Some(stored.map(|v| v.clamp(0.0, 1.0)))
}

fn resolve_generic_material(
    colors: &[RgbColor],
    mat: &MaterialGeneric,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> ResolvedMaterial {
    let ambient = resolve_color_table_entry(
        colors,
        mat.biased_ambient_index,
        losses,
        &format!("{label}.ambient"),
    );
    let diffuse = resolve_color_table_entry(
        colors,
        mat.biased_diffuse_index,
        losses,
        &format!("{label}.diffuse"),
    );
    let emissive = resolve_color_table_entry(
        colors,
        mat.biased_emissive_index,
        losses,
        &format!("{label}.emissive"),
    );
    let specular = resolve_color_table_entry(
        colors,
        mat.biased_specular_index,
        losses,
        &format!("{label}.specular"),
    );
    let shininess = (mat.shininess.is_finite() && mat.shininess >= 0.0).then_some(mat.shininess);
    let alphas_given = mat.ambient_alpha != 0.0
        || mat.diffuse_alpha != 0.0
        || mat.emissive_alpha != 0.0
        || mat.specular_alpha != 0.0;
    let stored_alphas = [
        mat.ambient_alpha,
        mat.diffuse_alpha,
        mat.emissive_alpha,
        mat.specular_alpha,
    ];
    if stored_alphas.iter().any(|v| Fraction::new(*v).is_none()) {
        losses.push(PrcLossCode::ColorOutOfRange.note(format!(
            "{label} holds an alpha outside 0 to 1, which is read as opaque"
        )));
    }
    let [ambient_alpha, diffuse_alpha, emissive_alpha, specular_alpha] =
        stored_alphas.map(|v| Fraction::new(v).map_or(1.0, Fraction::get));
    let name = (!mat.base.base.name.trim().is_empty()).then(|| mat.base.base.name.clone());
    ResolvedMaterial {
        name,
        ambient,
        diffuse,
        emissive,
        specular,
        shininess,
        ambient_alpha,
        diffuse_alpha,
        emissive_alpha,
        specular_alpha,
        alphas_given,
    }
}

fn resolve_line_pattern(lp: &LinePattern) -> ResolvedLinePattern {
    let lengths = lp
        .lengths
        .iter()
        .copied()
        .take(MAX_LINE_PATTERN_ELEMENTS)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .collect();
    let start_offset = if lp.start_offset.is_finite() {
        lp.start_offset
    } else {
        0.0
    };
    ResolvedLinePattern {
        lengths,
        start_offset,
        is_real_length: lp.is_real_length,
    }
}

/// Inputs for one file structure's graphics tables.
pub(super) struct GlobalsInput<'a> {
    pub(super) view: View<'a>,
    /// Start of the structure header in `view`.
    pub(super) header: usize,
    pub(super) uncompressed_files: &'a [(usize, u32)],
    pub(super) stream: usize,
    pub(super) fs: usize,
    pub(super) globals: &'a FileStructureGlobals,
}

/// Checks the pictures, adds them to the document and resolves the style
/// table. A broken picture or index costs only itself.
pub(super) fn resolve_globals(
    ctx: &DecodeContext<'_>,
    input: &GlobalsInput<'_>,
    picture_bytes: &mut usize,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<GlobalsLook, CodecError> {
    let &GlobalsInput {
        stream,
        fs,
        globals,
        ..
    } = input;
    if globals.pictures.len() > MAX_PICTURES_PER_FS {
        losses.push(PrcLossCode::PictureLimitExceeded.note(format!(
            "stream[{stream}] fs[{fs}] has {} pictures; the first {MAX_PICTURES_PER_FS} are read",
            globals.pictures.len()
        )));
    }
    // Pictures that name the same stored file in the same form share one asset.
    let mut seen: HashMap<(u32, u32, u32, u32), AssetId> = HashMap::new();
    let mut assets: Vec<Option<AssetId>> = Vec::with_capacity(globals.pictures.len());
    for (index, picture) in globals
        .pictures
        .iter()
        .take(MAX_PICTURES_PER_FS)
        .enumerate()
    {
        let key = (
            picture.biased_uncompressed_file_index,
            picture.format,
            picture.pixel_width,
            picture.pixel_height,
        );
        if let Some(existing) = seen.get(&key) {
            assets.push(Some(existing.clone()));
            continue;
        }
        let request = PictureRequest {
            stream_view: input.view,
            base_offset: input.header,
            uncompressed_files: input.uncompressed_files,
            picture,
            asset_id: ids::asset_picture_id(stream, fs, index)?,
            label: &format!("stream[{stream}] fs[{fs}] picture[{index}]"),
        };
        let asset = check_and_embed_picture(ctx, &request, picture_bytes, losses)?;
        assets.push(asset.map(|asset| {
            let id = asset.id.clone();
            seen.insert(key, id.clone());
            ir.model.assets.push(asset);
            id
        }));
    }

    let mut out = GlobalsLook::default();
    out.styles.reserve(globals.styles.len());
    for (index, style) in globals.styles.iter().enumerate() {
        let label = format!("stream[{stream}] fs[{fs}] style[{index}]");
        out.styles
            .push(resolve_one_style(globals, &assets, style, losses, &label));
    }
    Ok(out)
}

fn resolve_one_style(
    globals: &FileStructureGlobals,
    picture_assets: &[Option<AssetId>],
    style: &Style,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> ResolvedStyle {
    let line_width = if style.line_width.is_finite() && style.line_width > 0.0 {
        Some(style.line_width)
    } else {
        if !style.line_width.is_finite() || style.line_width < 0.0 {
            losses.push(PrcLossCode::StyleIndexUnresolved.note(format!(
                "{label} has invalid line width {}",
                style.line_width
            )));
        }
        None
    };

    let mut line_pattern = None;
    if style.biased_pattern_index != 0 {
        let index = style
            .biased_pattern_index
            .checked_sub(1)
            .and_then(|v| usize::try_from(v).ok());
        if style.is_vpicture {
            losses.push(PrcLossCode::FillPatternNotTransferred.note(format!(
                "{label} fills with pattern {}",
                style.biased_pattern_index
            )));
        } else if let Some(pattern) = index.and_then(|i| globals.line_patterns.get(i)) {
            line_pattern = Some(resolve_line_pattern(pattern));
        } else {
            losses.push(PrcLossCode::StyleIndexUnresolved.note(format!(
                "{label} names missing line pattern {}",
                style.biased_pattern_index
            )));
        }
    }

    let mut base_rgb = None;
    let mut material = None;
    let mut textures = Vec::new();
    if style.biased_color_index != 0 {
        if style.is_material {
            let mat_idx = style
                .biased_color_index
                .checked_sub(1)
                .and_then(|v| usize::try_from(v).ok());
            match mat_idx.and_then(|i| globals.materials.get(i)) {
                Some(MaterialEntry::Generic(gen_mat)) => {
                    material = Some(resolve_generic_material(
                        &globals.colors,
                        gen_mat,
                        losses,
                        label,
                    ));
                }
                Some(MaterialEntry::TextureApp(_)) => {
                    let start = mat_idx.unwrap_or(0);
                    let (trefs, gm_idx) = build_texture_refs(
                        &globals.materials,
                        &globals.textures,
                        picture_assets,
                        start,
                        losses,
                        label,
                    );
                    textures = trefs;
                    if let Some(gm) = gm_idx {
                        if let Some(MaterialEntry::Generic(gen_mat)) = globals.materials.get(gm) {
                            material = Some(resolve_generic_material(
                                &globals.colors,
                                gen_mat,
                                losses,
                                label,
                            ));
                        }
                    }
                }
                None => {
                    losses.push(PrcLossCode::StyleIndexUnresolved.note(format!(
                        "{label} references missing material index {}",
                        style.biased_color_index
                    )));
                }
            }
        } else {
            base_rgb =
                resolve_color_table_entry(&globals.colors, style.biased_color_index, losses, label);
        }
    }

    ResolvedStyle {
        name: (!style.base.base.name.trim().is_empty()).then(|| style.base.base.name.clone()),
        line_width,
        line_pattern,
        base_rgb,
        material,
        textures,
        opacity: style.transparency.map(|t| f64::from(t) / 255.0),
        additional_params: style.additional_params,
    }
}

fn canonical_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextureMapKey {
    map_channel: Option<u32>,
    u_offset: Option<u64>,
    v_offset: Option<u64>,
    u_scale: Option<u64>,
    v_scale: Option<u64>,
    rotation: Option<u64>,
    repeat_u: Option<bool>,
    repeat_v: Option<bool>,
    coordinates: Option<String>,
}

impl TextureMapKey {
    fn of(m: &TextureMap2d) -> Self {
        Self {
            map_channel: m.map_channel,
            u_offset: m.u_offset.map(|v| canonical_bits(v.get())),
            v_offset: m.v_offset.map(|v| canonical_bits(v.get())),
            u_scale: m.u_scale.map(|v| canonical_bits(v.get())),
            v_scale: m.v_scale.map(|v| canonical_bits(v.get())),
            rotation: m.rotation.map(|v| canonical_bits(v.get())),
            repeat_u: m.repeat_u,
            repeat_v: m.repeat_v,
            coordinates: m.coordinates.as_ref().map(|s| s.as_str().to_owned()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextureKey {
    asset: String,
    slot: String,
    schema: String,
    mapping: TextureMapKey,
}

impl TextureKey {
    fn of(t: &TextureRef) -> Self {
        let asset = match &t.asset_guid {
            TextureAssetId::Asset(id) => format!("asset:{}", id.as_str()),
            TextureAssetId::Guid(g) => format!("guid:{}", g.as_str()),
        };
        Self {
            asset,
            slot: t.slot.clone(),
            schema: t.schema.clone(),
            mapping: TextureMapKey::of(&t.mapping),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct AppearanceKey {
    schema: Option<String>,
    name: Option<String>,
    base_color: Option<[u64; 4]>,
    properties: Vec<(String, u64)>,
    textures: Vec<TextureKey>,
}

impl AppearanceKey {
    fn of(a: &Appearance) -> Self {
        let base_color = a.base_color.map(|c| {
            [
                canonical_bits(c.r()),
                canonical_bits(c.g()),
                canonical_bits(c.b()),
                canonical_bits(c.a()),
            ]
        });
        let properties = a
            .properties
            .iter()
            .map(|(k, v)| (k.as_str().to_owned(), canonical_bits(v.get())))
            .collect();
        let textures = a.textures.iter().map(TextureKey::of).collect();
        Self {
            schema: a.schema.clone(),
            name: a.name.clone(),
            base_color,
            properties,
            textures,
        }
    }
}

/// Deduplicating pool of CADIR [`Appearance`] records across a PRC stream.
#[derive(Debug, Default)]
pub(super) struct AppearancePool {
    stream_idx: usize,
    by_key: HashMap<AppearanceKey, AppearanceId>,
    appearances: Vec<Appearance>,
    limit_reported: bool,
}

impl AppearancePool {
    /// Creates an empty pool scoped to `stream_idx`.
    pub(super) fn new(stream_idx: usize) -> Self {
        Self {
            stream_idx,
            by_key: HashMap::new(),
            appearances: Vec::new(),
            limit_reported: false,
        }
    }

    /// Inserts `candidate` if no semantically equal appearance exists yet, and
    /// returns the canonical [`AppearanceId`].
    pub(super) fn intern(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut candidate: Appearance,
        fs_idx: usize,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let key = AppearanceKey::of(&candidate);
        if let Some(existing) = self.by_key.get(&key) {
            return Ok(Some(existing.clone()));
        }
        if self.appearances.len() >= MAX_APPEARANCES {
            if !self.limit_reported {
                self.limit_reported = true;
                losses.push(PrcLossCode::AppearanceLimitExceeded.note(format!(
                    "stream[{}] exceeded appearance pool limit {MAX_APPEARANCES}",
                    self.stream_idx
                )));
            }
            return Ok(None);
        }
        let slot = self.appearances.len();
        let id = ids::appearance_style_id(self.stream_idx, fs_idx, slot)?;
        ctx.charge_entities(1, "PRC appearance")?;
        candidate.id = id.clone();
        self.by_key.insert(key, id.clone());
        self.appearances.push(candidate);
        Ok(Some(id))
    }

    /// The appearance that the styles of `channels` describe together.
    pub(super) fn intern_channels(
        &mut self,
        ctx: &DecodeContext<'_>,
        tables: &[GlobalsLook],
        channels: &Channels,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let mut get_style = |sr: Option<StyleRef>| {
            let sr = sr.filter(|sr| sr.style != 0)?;
            let found = tables.get(sr.fs).and_then(|table| table.style(sr.style));
            if found.is_none() {
                losses.push(
                    PrcLossCode::StyleIndexUnresolved
                        .note(format!("fs[{}] has no style {}", sr.fs, sr.style)),
                );
            }
            Some((sr.fs, found?))
        };

        let color_entry = get_style(channels.color);
        let trans_entry = get_style(channels.transparency);
        let lp_entry = get_style(channels.line_pattern);
        let lw_entry = get_style(channels.line_width);

        if color_entry.is_none()
            && trans_entry.is_none()
            && lp_entry.is_none()
            && lw_entry.is_none()
        {
            return Ok(None);
        }

        let owner_fs = color_entry
            .or(trans_entry)
            .or(lw_entry)
            .or(lp_entry)
            .map_or(0, |(fs, _)| fs);

        let mut properties: BTreeMap<NonBlankString, FiniteReal> = BTreeMap::new();
        let mut insert_prop = |name: &str, value: f64| {
            if let (Some(k), Some(v)) = (NonBlankString::new(name), FiniteReal::new(value)) {
                properties.insert(k, v);
            }
        };

        let mut schema = "prc_style";
        let mut name = None;
        let mut base_color: Option<Color> = None;
        let mut textures: Vec<TextureRef> = Vec::new();
        let mut base_alpha: f64 = 1.0;

        if let Some((_, cs)) = color_entry {
            name.clone_from(&cs.name);
            if !cs.textures.is_empty() {
                schema = "prc_texture";
                textures.clone_from(&cs.textures);
            }
            if let Some(mat) = &cs.material {
                if schema != "prc_texture" {
                    schema = "prc_material";
                }
                if name.is_none() {
                    name.clone_from(&mat.name);
                }
                if let Some([r, g, b]) = mat.ambient {
                    insert_prop("ambient.r", r);
                    insert_prop("ambient.g", g);
                    insert_prop("ambient.b", b);
                    if mat.alphas_given {
                        insert_prop("ambient.a", mat.ambient_alpha);
                    }
                }
                if let Some([r, g, b]) = mat.diffuse {
                    insert_prop("diffuse.r", r);
                    insert_prop("diffuse.g", g);
                    insert_prop("diffuse.b", b);
                    if mat.alphas_given {
                        insert_prop("diffuse.a", mat.diffuse_alpha);
                    }
                    // A diffuse alpha of zero states no opacity.
                    if mat.diffuse_alpha > 0.0 {
                        base_alpha = mat.diffuse_alpha;
                    }
                }
                if let Some([r, g, b]) = mat.emissive {
                    insert_prop("emissive.r", r);
                    insert_prop("emissive.g", g);
                    insert_prop("emissive.b", b);
                    if mat.alphas_given {
                        insert_prop("emissive.a", mat.emissive_alpha);
                    }
                }
                if let Some([r, g, b]) = mat.specular {
                    insert_prop("specular.r", r);
                    insert_prop("specular.g", g);
                    insert_prop("specular.b", b);
                    if mat.alphas_given {
                        insert_prop("specular.a", mat.specular_alpha);
                    }
                }
                if let Some(sh) = mat.shininess {
                    insert_prop("shininess", sh);
                }
                let rgb = if schema == "prc_texture" {
                    [1.0, 1.0, 1.0]
                } else {
                    mat.diffuse.or(mat.ambient).unwrap_or([1.0, 1.0, 1.0])
                };
                base_color = Color::new(rgb[0], rgb[1], rgb[2], base_alpha);
            } else if let Some([r, g, b]) = cs.base_rgb {
                base_color = Color::new(r, g, b, 1.0);
            } else if schema == "prc_texture" {
                base_color = Color::new(1.0, 1.0, 1.0, 1.0);
            }

            if let Some(rp1) = cs.additional_params[0] {
                insert_prop("rendering.additional_1", f64::from(rp1));
            }
            if let Some(rp2) = cs.additional_params[1] {
                insert_prop("rendering.additional_2", f64::from(rp2));
            }
            if let Some(rp3) = cs.additional_params[2] {
                insert_prop("rendering.additional_3", f64::from(rp3));
            }
        }

        if let Some((_, ts)) = trans_entry {
            if let Some(a) = ts.opacity {
                // A style that is not opaque states the opacity itself: a
                // material under it repeats that value in its own alpha.
                let effective = if a < 1.0 {
                    a
                } else {
                    base_color.map_or(base_alpha, Color::a)
                };
                base_color = match base_color {
                    Some(c) => Color::new(c.r(), c.g(), c.b(), effective),
                    None => {
                        schema = "prc_transparency";
                        insert_prop("opacity", effective);
                        None
                    }
                };
            }
        }

        if let Some((_, ws)) = lw_entry {
            if let Some(lw) = ws.line_width {
                insert_prop("line_width", lw);
            }
        }

        if let Some((_, ls)) = lp_entry {
            if let Some(lp) = ls.line_pattern.as_ref().filter(|lp| !lp.lengths.is_empty()) {
                insert_prop("line_pattern.start_offset", lp.start_offset);
                insert_prop(
                    "line_pattern.is_real_length",
                    if lp.is_real_length { 1.0 } else { 0.0 },
                );
                for (i, &len) in lp.lengths.iter().enumerate() {
                    insert_prop(&format!("line_pattern.length.{i}"), len);
                }
            }
        }

        if base_color.is_none() && properties.is_empty() && textures.is_empty() {
            return Ok(None);
        }

        let placeholder_id = ids::appearance_style_id(self.stream_idx, owner_fs, 0)?;
        let candidate = Appearance {
            name,
            schema: Some(schema.to_owned()),
            base_color,
            properties,
            textures,
            ..Appearance::new(placeholder_id)
        };
        self.intern(ctx, candidate, owner_fs, losses)
    }

    /// Consumes the pool and returns all deduplicated appearances in insertion
    /// order.
    pub(super) fn into_appearances(self) -> Vec<Appearance> {
        self.appearances
    }
}
