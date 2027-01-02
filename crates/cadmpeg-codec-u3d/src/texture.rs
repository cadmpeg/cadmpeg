// SPDX-License-Identifier: Apache-2.0
//! Bounded ECMA-363 §9.8.5 `Texture Declaration` (`0xFFFFFF55`) and §9.8.6
//! `Texture Continuation` (`0xFFFFFF5C`) parsing and media validation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, ParseError, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{JPEG_MAGIC, PNG_MAGIC};

/// Maximum `Texture Declaration` blocks admitted per U3D stream.
// resource-cap: MAX_TEXTURES_PER_STREAM = 2
pub(crate) const MAX_TEXTURES_PER_STREAM: usize = 1_024;

/// Maximum continuation image descriptors admitted per `Texture Declaration`.
// resource-cap: MAX_TEXTURE_CONTINUATIONS = 2
const MAX_TEXTURE_CONTINUATIONS: usize = 16;

/// Maximum external URL strings parsed from one continuation image descriptor.
// resource-cap: MAX_TEXTURE_URLS = 2
const MAX_TEXTURE_URLS: usize = 16;

/// Maximum decoded byte length admitted for one embedded texture payload.
// resource-cap: MAX_TEXTURE_IMAGE_BYTES = 4
const MAX_TEXTURE_IMAGE_BYTES: usize = 32 * 1024 * 1024;

/// Maximum total embedded texture bytes retained across one U3D stream.
// resource-cap: MAX_TOTAL_TEXTURE_BYTES = 4
pub(crate) const MAX_TOTAL_TEXTURE_BYTES: usize = 128 * 1024 * 1024;

/// Maximum work steps charged while parsing texture headers and continuations.
// resource-cap: MAX_TEXTURE_WORK = 2
const MAX_TEXTURE_WORK: usize = 4_096;

/// Image compression codes defined by ECMA-363 §9.8.5.4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum U3dTextureCompression {
    /// JPEG 24-bit color (`1`).
    Jpeg24,
    /// PNG (`2`).
    Png,
    /// JPEG 8-bit grayscale (`3`).
    Jpeg8,
    /// TIFF (`4`) — recognized, not currently lowered as an embedded web asset.
    Tiff,
    /// Unrecognized compression code.
    Unknown(u8),
}

impl U3dTextureCompression {
    pub(crate) const fn from_raw(raw: u8) -> Self {
        match raw {
            1 => Self::Jpeg24,
            2 => Self::Png,
            3 => Self::Jpeg8,
            4 => Self::Tiff,
            other => Self::Unknown(other),
        }
    }

    pub(crate) const fn supported_media_type(self) -> Option<&'static str> {
        match self {
            Self::Jpeg24 | Self::Jpeg8 => Some("image/jpeg"),
            Self::Png => Some("image/png"),
            Self::Tiff | Self::Unknown(_) => None,
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Jpeg24 => "jpeg-24".to_owned(),
            Self::Jpeg8 => "jpeg-8".to_owned(),
            Self::Png => "png".to_owned(),
            Self::Tiff => "tiff".to_owned(),
            Self::Unknown(code) => format!("unknown({code})"),
        }
    }
}

/// One continuation image descriptor from `Texture Declaration` (§9.8.5.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct U3dTextureImageDescriptor {
    pub(crate) compression: U3dTextureCompression,
    pub(crate) alpha_channel: u8,
    pub(crate) blue_channel: u8,
    pub(crate) green_channel: u8,
    pub(crate) red_channel: u8,
    pub(crate) external_url: bool,
    pub(crate) image_data_byte_count: u32,
    pub(crate) urls: Vec<String>,
}

/// Parsed ECMA-363 §9.8.5 `Texture Declaration` (`0xFFFFFF55`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct U3dTextureDeclaration {
    pub(crate) name: String,
    pub(crate) height: u32,
    pub(crate) width: u32,
    pub(crate) image_type: u8,
    pub(crate) continuations: Vec<U3dTextureImageDescriptor>,
}

/// Parsed ECMA-363 §9.8.6 `Texture Continuation` (`0xFFFFFF5C`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct U3dTextureContinuation {
    pub(crate) name: String,
    pub(crate) image_index: u32,
    pub(crate) data: Vec<u8>,
}

/// Outcome of resolving a declared texture against its continuation blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedTexture {
    /// Embedded PNG or JPEG bytes ready for `cadmpeg_ir::assets::Asset`.
    Embedded {
        name: String,
        media_type: &'static str,
        bytes: Vec<u8>,
    },
    /// Texture cannot be lowered as an embedded PNG/JPEG asset; records reason.
    Pending { name: String, reason: String },
}

/// Parses an ECMA-363 §9.8.5 `Texture Declaration` (`0xFFFFFF55`) payload.
pub(crate) fn parse_texture_declaration(
    mut view: View<'_>,
    budget: &WorkBudget,
) -> Result<U3dTextureDeclaration, String> {
    if !budget.charge() {
        return Err("U3D texture declaration exceeded work budget".into());
    }
    let name = read_string(&mut view)?;
    let rem = remaining_len(&view);
    if rem < 13 {
        return Err(format!(
            "U3D texture declaration `{name}` truncated (remaining {rem} bytes)"
        ));
    }
    let height = view.req_u32_le().map_err(map_parse_err)?;
    let width = view.req_u32_le().map_err(map_parse_err)?;
    let image_type = view.req_u8().map_err(map_parse_err)?;
    let cont_count_u32 = view.req_u32_le().map_err(map_parse_err)?;
    let cont_count = usize::try_from(cont_count_u32)
        .map_err(|_| "U3D texture continuation count exceeds usize".to_owned())?;
    if cont_count > MAX_TEXTURE_CONTINUATIONS {
        return Err(format!(
            "U3D texture continuation count {cont_count} exceeds limit {MAX_TEXTURE_CONTINUATIONS}"
        ));
    }
    // Each descriptor has 6 u8 fields + 1 u32 byte count = 10 bytes minimum.
    let bounded = view
        .counted(u64_from_index(cont_count), 10)
        .ok_or_else(|| "U3D texture continuation descriptors exceed block length".to_owned())?;
    let mut continuations = Vec::new();
    for _ in 0..bounded.get() {
        if !budget.charge() {
            return Err("U3D texture descriptor loop exceeded work budget".into());
        }
        let compression = U3dTextureCompression::from_raw(view.req_u8().map_err(map_parse_err)?);
        let alpha_channel = view.req_u8().map_err(map_parse_err)?;
        let blue_channel = view.req_u8().map_err(map_parse_err)?;
        let green_channel = view.req_u8().map_err(map_parse_err)?;
        let red_channel = view.req_u8().map_err(map_parse_err)?;
        let image_attributes = view.req_u8().map_err(map_parse_err)?;
        let external_url = (image_attributes & 0x01) != 0;
        let image_data_byte_count = view.req_u32_le().map_err(map_parse_err)?;
        let mut urls = Vec::new();
        if external_url && remaining_len(&view) >= 4 {
            let url_count_u32 = view.req_u32_le().map_err(map_parse_err)?;
            let url_count = usize::try_from(url_count_u32)
                .map_err(|_| "U3D texture URL count exceeds usize".to_owned())?;
            if url_count > MAX_TEXTURE_URLS {
                return Err(format!(
                    "U3D texture URL count {url_count} exceeds limit {MAX_TEXTURE_URLS}"
                ));
            }
            let bounded_urls = view
                .counted(u64_from_index(url_count), 2)
                .ok_or_else(|| "U3D texture URL list exceeds block length".to_owned())?;
            for _ in 0..bounded_urls.get() {
                urls.push(read_string(&mut view)?);
            }
        }
        continuations.push(U3dTextureImageDescriptor {
            compression,
            alpha_channel,
            blue_channel,
            green_channel,
            red_channel,
            external_url,
            image_data_byte_count,
            urls,
        });
    }

    Ok(U3dTextureDeclaration {
        name,
        height,
        width,
        image_type,
        continuations,
    })
}

/// Parses an ECMA-363 §9.8.6 `Texture Continuation` (`0xFFFFFF5C`) payload.
pub(crate) fn parse_texture_continuation(
    mut view: View<'_>,
    budget: &WorkBudget,
    current_total_bytes: usize,
) -> Result<U3dTextureContinuation, String> {
    if !budget.charge() {
        return Err("U3D texture continuation exceeded work budget".into());
    }
    let name = read_string(&mut view)?;
    let image_index = view.req_u32_le().map_err(map_parse_err)?;
    let payload_len = remaining_len(&view);
    if payload_len > MAX_TEXTURE_IMAGE_BYTES {
        return Err(format!(
            "U3D texture continuation `{name}` image size {payload_len} exceeds limit {MAX_TEXTURE_IMAGE_BYTES}"
        ));
    }
    let next_total = current_total_bytes
        .checked_add(payload_len)
        .ok_or_else(|| "U3D total texture byte count overflow".to_owned())?;
    if next_total > MAX_TOTAL_TEXTURE_BYTES {
        return Err(format!(
            "U3D total texture bytes {next_total} exceeds limit {MAX_TOTAL_TEXTURE_BYTES}"
        ));
    }
    let raw = view.req_take(payload_len).map_err(map_parse_err)?;
    Ok(U3dTextureContinuation {
        name,
        image_index,
        data: raw.to_vec(),
    })
}

/// Resolves all parsed texture declarations against their continuation payloads
/// into either embedded PNG/JPEG images or honest pending diagnostics.
pub(crate) fn resolve_textures(
    declarations: &[U3dTextureDeclaration],
    continuations: &[U3dTextureContinuation],
) -> Vec<ResolvedTexture> {
    let mut by_key: BTreeMap<(&str, u32), &[u8]> = BTreeMap::new();
    for cont in continuations {
        by_key
            .entry((cont.name.as_str(), cont.image_index))
            .or_insert(cont.data.as_slice());
    }

    let mut resolved = Vec::new();
    for decl in declarations {
        let Some(desc) = decl.continuations.first() else {
            resolved.push(ResolvedTexture::Pending {
                name: decl.name.clone(),
                reason: "texture declaration carries no continuation image descriptors".to_owned(),
            });
            continue;
        };
        if desc.external_url {
            resolved.push(ResolvedTexture::Pending {
                name: decl.name.clone(),
                reason: "external URL texture is not embedded".to_owned(),
            });
            continue;
        }
        let Some(media_type) = desc.compression.supported_media_type() else {
            resolved.push(ResolvedTexture::Pending {
                name: decl.name.clone(),
                reason: format!(
                    "unsupported texture compression `{}`",
                    desc.compression.label()
                ),
            });
            continue;
        };
        let Some(&raw_bytes) = by_key.get(&(decl.name.as_str(), 0)) else {
            resolved.push(ResolvedTexture::Pending {
                name: decl.name.clone(),
                reason: "missing texture continuation block 0".to_owned(),
            });
            continue;
        };
        let expected_len = usize::try_from(desc.image_data_byte_count).ok();
        let slice = match expected_len {
            Some(0) | None => raw_bytes,
            Some(len) => {
                if raw_bytes.len() < len {
                    resolved.push(ResolvedTexture::Pending {
                        name: decl.name.clone(),
                        reason: format!(
                            "texture continuation truncated ({} < {len} declared bytes)",
                            raw_bytes.len()
                        ),
                    });
                    continue;
                }
                match raw_bytes.get(..len) {
                    Some(s) => s,
                    None => {
                        resolved.push(ResolvedTexture::Pending {
                            name: decl.name.clone(),
                            reason: "texture continuation slice out of bounds".to_owned(),
                        });
                        continue;
                    }
                }
            }
        };
        if !matches_image_magic(desc.compression, slice) {
            resolved.push(ResolvedTexture::Pending {
                name: decl.name.clone(),
                reason: format!(
                    "texture continuation bytes do not match declared {} signature",
                    desc.compression.label()
                ),
            });
            continue;
        }
        resolved.push(ResolvedTexture::Embedded {
            name: decl.name.clone(),
            media_type,
            bytes: slice.to_vec(),
        });
    }
    resolved
}

fn matches_image_magic(compression: U3dTextureCompression, bytes: &[u8]) -> bool {
    match compression {
        U3dTextureCompression::Png => bytes.starts_with(&PNG_MAGIC),
        U3dTextureCompression::Jpeg24 | U3dTextureCompression::Jpeg8 => {
            bytes.starts_with(&JPEG_MAGIC)
        }
        U3dTextureCompression::Tiff | U3dTextureCompression::Unknown(_) => false,
    }
}

fn map_parse_err(error: ParseError) -> String {
    CodecError::from(error).to_string()
}

fn read_string(view: &mut View<'_>) -> Result<String, String> {
    let len = usize::from(view.req_u16_le().map_err(map_parse_err)?);
    let raw = view.req_take(len).map_err(map_parse_err)?;
    Ok(String::from_utf8_lossy(raw).into_owned())
}

fn remaining_len(view: &View<'_>) -> usize {
    view.window().get(view.read_len()..).map_or(0, <[u8]>::len)
}

/// Returns a fresh local [`WorkBudget`] sized for texture parsing in one U3D
/// stream.
pub(crate) fn new_texture_budget() -> WorkBudget {
    WorkBudget::new(MAX_TEXTURE_WORK)
}
