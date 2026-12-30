// SPDX-License-Identifier: Apache-2.0
//! Embedded and externally referenced document resources.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;

use crate::ids::Identity;

crate::ids::id_type!(
    /// Stable identity of one document asset.
    AssetId, compose
);

/// Nonempty embedded asset bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
#[derive(cadmpeg_derive::Identities)]
pub struct AssetData(#[serde(with = "crate::bytes")] Vec<u8>);

#[cfg(feature = "schema")]
impl JsonSchema for AssetData {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "AssetData".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        // The final alphabet symbols before padding have zero unused bits.
        // The separate alphabet check also rejects a trailing line terminator,
        // which some regular-expression engines permit before `$`.
        schemars::json_schema!({
            "description": "Nonempty embedded asset bytes, in base64.",
            "type": "string",
            "minLength": 4,
            "contentEncoding": "base64",
            "pattern": "^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/][AQgw]==|[A-Za-z0-9+/]{2}[AEIMQUYcgkosw048]=)?$",
            "not": {"pattern": "[^A-Za-z0-9+/=]"}
        })
    }
}

impl AssetData {
    /// Construct nonempty embedded bytes.
    pub fn new(data: Vec<u8>) -> Option<Self> {
        (!data.is_empty()).then_some(Self(data))
    }

    /// The bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl<'de> Deserialize<'de> for AssetData {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(crate::bytes::deserialize(deserializer)?)
            .ok_or_else(|| serde::de::Error::custom("asset data must not be empty"))
    }
}

/// Bytes or location supplying an asset's content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum AssetContent {
    /// Content embedded in the decoded document.
    Embedded {
        /// Exact resource bytes.
        data: AssetData,
    },
    /// Content resolved outside the decoded document.
    External {
        /// Stable external resource identifier or URI.
        #[serde(deserialize_with = "deserialize_uri")]
        uri: NonBlankString,
    },
}

/// A document resource referenced by model, drawing, or presentation entities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "AssetWire")]
#[derive(cadmpeg_derive::Identities)]
pub struct Asset {
    /// Stable asset identity.
    pub id: AssetId,
    /// Source display name or basename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<NonBlankString>,
    /// IANA media type when identified from the source container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<NonBlankString>,
    /// Embedded bytes or an external resource location.
    pub content: AssetContent,
    /// Native record the asset projects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

entity_schema!(Asset, Asset);

fn deserialize_uri<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<NonBlankString, D::Error> {
    NonBlankString::new(String::deserialize(deserializer)?)
        .ok_or_else(|| serde::de::Error::custom("asset uri must not be empty"))
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct AssetWire {
    /// Stable asset identity.
    id: AssetId,
    /// Source display name or basename.
    #[serde(default, deserialize_with = "deserialize_asset_wire_name")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<NonBlankString>"))]
    name: Option<String>,
    /// IANA media type when identified from the source container.
    #[serde(default, deserialize_with = "deserialize_asset_wire_media_type")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<NonBlankString>"))]
    media_type: Option<String>,
    /// Embedded bytes or an external resource location.
    content: AssetContent,
    /// Native record the asset projects.
    #[serde(default, deserialize_with = "deserialize_native_ref")]
    native_ref: Option<Identity>,
}

/// Wraps a Windows device-independent bitmap (`CF_DIB` payload starting at its
/// `BITMAPINFOHEADER`) in a 14-byte `BM` file header up to `max_bytes`.
///
/// # Errors
///
/// Returns a short static reason when the header is truncated or inconsistent,
/// arithmetic overflows, or the wrapped bitmap exceeds `max_bytes`.
pub fn wrap_dib_as_bmp(dib: &[u8], max_bytes: usize) -> Result<Vec<u8>, &'static str> {
    use cadmpeg_core::decode::View;
    let header_size = View::u32_le_at(dib, 0)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or("CF_DIB payload is shorter than BITMAPINFOHEADER")?;
    if header_size < 40 || header_size > dib.len() {
        return Err("CF_DIB payload declares an invalid BITMAPINFOHEADER size");
    }
    let bit_count = View::u16_le_at(dib, 14).ok_or("CF_DIB payload omits bit depth")?;
    let colors_used = View::u32_le_at(dib, 32).unwrap_or(0);
    let palette_entries = if colors_used != 0 {
        usize::try_from(colors_used).map_err(|_| "CF_DIB palette count overflow")?
    } else if bit_count > 0 && bit_count <= 8 {
        1_usize
            .checked_shl(u32::from(bit_count))
            .ok_or("CF_DIB palette shift overflow")?
    } else {
        0
    };
    let palette_bytes = palette_entries
        .checked_mul(4)
        .ok_or("CF_DIB palette byte length overflow")?;
    let pixel_offset = 14_usize
        .checked_add(header_size)
        .and_then(|value| value.checked_add(palette_bytes))
        .ok_or("BMP pixel offset overflow")?;
    let total_size = 14_usize
        .checked_add(dib.len())
        .ok_or("BMP file size overflow")?;
    if pixel_offset > total_size || total_size > max_bytes {
        return Err("BMP preview size exceeds bounds or pixel offset");
    }
    let total_u32 = u32::try_from(total_size).map_err(|_| "BMP file size exceeds u32")?;
    let offset_u32 = u32::try_from(pixel_offset).map_err(|_| "BMP pixel offset exceeds u32")?;

    let mut bmp = Vec::new();
    bmp.try_reserve_exact(total_size)
        .map_err(|_| "BMP preview allocation failed")?;
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&total_u32.to_le_bytes());
    bmp.extend_from_slice(&0_u32.to_le_bytes());
    bmp.extend_from_slice(&offset_u32.to_le_bytes());
    bmp.extend_from_slice(dib);
    Ok(bmp)
}

/// Builds an embedded `image/bmp` [`Asset`] from non-empty BMP bytes.
///
/// # Errors
///
/// Returns an error when `bytes` is empty or [`Asset::try_new`] refuses the
/// asset fields.
pub fn bmp_preview_asset(
    id: AssetId,
    name: impl Into<String>,
    bytes: Vec<u8>,
) -> Result<Asset, String> {
    let data = AssetData::new(bytes).ok_or_else(|| "asset data must not be empty".to_owned())?;
    Asset::try_new(
        id,
        Some(name.into()),
        Some("image/bmp".into()),
        AssetContent::Embedded { data },
        None,
    )
}

/// Leading signature of a PNG image payload.
pub const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, 0x0a];

/// Leading signature of a JPEG image payload.
pub const JPEG_MAGIC: [u8; 3] = [0xff, 0xd8, 0xff];

/// The IANA media type matching the leading signature bytes of a PNG, JPEG,
/// BMP, WebP, GIF, or TIFF image payload.
#[must_use]
pub fn image_media_type_from_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&PNG_MAGIC) {
        Some("image/png")
    } else if bytes.starts_with(&JPEG_MAGIC) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some("image/tiff")
    } else {
        None
    }
}

/// The media type that the extension of the image file `name` states.
#[must_use]
pub fn image_media_type(name: &str) -> Option<&'static str> {
    let (_, extension) = name.rsplit_once('.')?;
    [
        ("png", "image/png"),
        ("jpg", "image/jpeg"),
        ("jpeg", "image/jpeg"),
        ("gif", "image/gif"),
        ("bmp", "image/bmp"),
        ("tif", "image/tiff"),
        ("tiff", "image/tiff"),
        ("svg", "image/svg+xml"),
        ("webp", "image/webp"),
        ("tga", "image/x-tga"),
        ("exr", "image/x-exr"),
        ("hdr", "image/vnd.radiance"),
        ("dds", "image/vnd-ms.dds"),
        ("ktx2", "image/ktx2"),
    ]
    .into_iter()
    .find_map(|(known, media_type)| extension.eq_ignore_ascii_case(known).then_some(media_type))
}

impl Asset {
    /// The asset that holds a copy of `bytes`, or `None` for empty bytes. The
    /// copy counts against the retained bytes of `ctx` as `operation`.
    ///
    /// # Errors
    ///
    /// Refuses a copy above the limit of `ctx`, and a blank `name` or
    /// `media_type`.
    pub fn embed(
        ctx: &DecodeContext<'_>,
        operation: &'static str,
        id: AssetId,
        name: Option<&str>,
        media_type: Option<&str>,
        bytes: &[u8],
    ) -> Result<Option<Self>, CodecError> {
        if bytes.is_empty() {
            return Ok(None);
        }
        ctx.retain_bytes(u64_from_index(bytes.len()), operation)?;
        let Some(data) = AssetData::new(bytes.to_vec()) else {
            return Ok(None);
        };
        Self::try_new(
            id,
            name.map(str::to_owned),
            media_type.map(str::to_owned),
            AssetContent::Embedded { data },
            None,
        )
        .map(Some)
        .map_err(CodecError::Malformed)
    }

    /// Construct an asset with nonempty optional metadata.
    pub fn try_new(
        id: AssetId,
        name: Option<String>,
        media_type: Option<String>,
        content: AssetContent,
        native_ref: Option<Identity>,
    ) -> Result<Self, String> {
        let name = name
            .map(|name| {
                NonBlankString::new(name).ok_or_else(|| "asset name must not be empty".to_owned())
            })
            .transpose()?;
        let media_type = media_type
            .map(|media_type| {
                NonBlankString::new(media_type)
                    .ok_or_else(|| "asset media_type must not be empty".to_owned())
            })
            .transpose()?;
        Ok(Self {
            id,
            name,
            media_type,
            content,
            native_ref,
        })
    }
}

impl TryFrom<AssetWire> for Asset {
    type Error = String;

    fn try_from(wire: AssetWire) -> Result<Self, Self::Error> {
        Self::try_new(
            wire.id,
            wire.name,
            wire.media_type,
            wire.content,
            wire.native_ref,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Asset, AssetContent, AssetData, AssetId};
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn complete_document_admission_requires_nonempty_canonical_asset_bytes() {
        let empty = json::to_value(crate::CadIr::empty()).unwrap();
        let document = |data: &str| {
            let mut wire = empty.clone();
            wire["model"]["assets"] = cadmpeg_core::json!([{
                "id": "test:assets:asset#embedded",
                "content": {"kind": "embedded", "data": data}
            }]);
            wire
        };
        for (encoded, bytes) in [
            ("AA==", vec![0]),
            ("AAA=", vec![0, 0]),
            ("AAAA", vec![0, 0, 0]),
        ] {
            let wire = document(encoded);
            let ir: crate::CadIr = json::from_value(wire.clone()).unwrap();
            let AssetContent::Embedded { data } = &ir.model.assets[0].content else {
                panic!("embedded fixture changed content family");
            };
            assert_eq!(data.0, bytes);
            assert_eq!(json::to_value(ir).unwrap(), wire);
        }
        for encoded in ["", "AA", "AA=", "AAAA=", "AB==", "AAB=", "AA==\n", "__8="] {
            assert!(
                json::from_value::<crate::CadIr>(document(encoded)).is_err(),
                "accepted invalid embedded bytes {encoded:?}"
            );
        }
    }

    #[test]
    fn an_embedded_copy_is_charged_and_empty_bytes_give_no_asset() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

        let id = || AssetId::mint("test:assets:asset#embedded").unwrap();
        for (limit, admitted) in [(3, true), (2, false)] {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_retained_bytes = limit;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            assert_eq!(
                Asset::embed(&ctx, "retain a test image", id(), None, None, b"").unwrap(),
                None
            );
            let copy = Asset::embed(
                &ctx,
                "retain a test image",
                id(),
                Some("a.PNG"),
                super::image_media_type("a.PNG"),
                b"PNG",
            );
            if admitted {
                let asset = copy.unwrap().unwrap();
                assert_eq!(asset.media_type.unwrap().as_str(), "image/png");
                assert_eq!(
                    asset.content,
                    AssetContent::Embedded {
                        data: AssetData::new(b"PNG".to_vec()).unwrap()
                    }
                );
            } else {
                assert!(matches!(
                    copy,
                    Err(cadmpeg_core::CodecError::ResourceLimit(limit))
                        if limit.dimension == ResourceDimension::RetainedBytes
                            && limit.operation == "retain a test image"
                ));
            }
        }
    }

    #[test]
    fn asset_admission_rejects_empty_content_and_metadata() {
        assert!(AssetData::new(Vec::new()).is_none());
        for (field, content) in [
            (
                "data",
                cadmpeg_core::json!({"kind": "embedded", "data": ""}),
            ),
            ("uri", cadmpeg_core::json!({"kind": "external", "uri": ""})),
        ] {
            let error = json::from_value::<AssetContent>(content).expect_err("empty content");
            assert!(error.to_string().contains(field));
        }
        for field in ["name", "media_type"] {
            let mut value = cadmpeg_core::json!({"id": "synthetic:test:asset#asset", "content": {"kind": "embedded", "data": "AA=="}});
            value[field] = cadmpeg_core::json!("");
            let error = json::from_value::<Asset>(value).expect_err("empty metadata");
            assert!(error.to_string().contains(field));
        }
        let content = AssetContent::Embedded {
            data: AssetData::new(vec![0]).expect("nonempty data"),
        };
        assert!(Asset::try_new(
            AssetId::mint("synthetic:test:asset#asset").expect("id"),
            Some(String::new()),
            None,
            content.clone(),
            None
        )
        .is_err());
        assert!(Asset::try_new(
            AssetId::mint("synthetic:test:asset#asset").expect("id"),
            None,
            Some(String::new()),
            content,
            None
        )
        .is_err());
        for content in [
            cadmpeg_core::json!({"kind": "embedded", "data": "AA=="}),
            cadmpeg_core::json!({"kind": "external", "uri": " u "}),
        ] {
            let value = cadmpeg_core::json!({"id": "synthetic:test:asset#asset", "name": " n ", "media_type": " m ", "content": content});
            let asset: Asset = json::from_value(value.clone()).expect("valid asset");
            assert_eq!(json::to_value(asset).expect("serialize asset"), value);
        }
    }

    #[test]
    fn sniffs_supported_image_signatures() {
        use super::{image_media_type_from_bytes, PNG_MAGIC};
        assert_eq!(image_media_type_from_bytes(&PNG_MAGIC), Some("image/png"));
        assert_eq!(
            image_media_type_from_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        assert_eq!(
            image_media_type_from_bytes(b"BM\x00\x00"),
            Some("image/bmp")
        );
        assert_eq!(
            image_media_type_from_bytes(b"RIFF\x10\x00\x00\x00WEBP"),
            Some("image/webp")
        );
        assert_eq!(image_media_type_from_bytes(b"GIF89a"), Some("image/gif"));
        assert_eq!(image_media_type_from_bytes(b"GIF87a"), Some("image/gif"));
        assert_eq!(
            image_media_type_from_bytes(b"II*\0\x08\x00\x00\x00"),
            Some("image/tiff")
        );
        assert_eq!(
            image_media_type_from_bytes(b"MM\0*\x00\x00\x00\x08"),
            Some("image/tiff")
        );
        assert_eq!(
            image_media_type_from_bytes(b"RIFF\x10\x00\x00\x00WAVE"),
            None
        );
        assert_eq!(image_media_type_from_bytes(b"NOT_AN_IMAGE"), None);
    }
}

cadmpeg_core::named_optional_field!(deserialize_native_ref, Identity, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_asset_wire_name, String, "name");
cadmpeg_core::named_optional_field!(deserialize_asset_wire_media_type, String, "media_type");
