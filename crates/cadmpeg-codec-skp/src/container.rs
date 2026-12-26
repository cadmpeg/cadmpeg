// SPDX-License-Identifier: Apache-2.0
//! `SketchUp` `.skp` preamble detection, container opening, and inspection summary.

use std::collections::BTreeMap;

use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::container::{
    ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::classic::{self, ClassicHeader};
use crate::dialect::{self, SkpDialect};
use crate::loss::SkpLossCode;
use crate::vff::{self, VffHeader};

pub(crate) const MFC_UTF16_MARKER: [u8; 3] = [0xFF, 0xFE, 0xFF];

/// 32-byte UTF-16LE MFC string `"SketchUp Model"`.
pub(crate) const SKP_MAGIC_PREFIX: [u8; 32] = [
    0xFF, 0xFE, 0xFF, 0x0E, b'S', 0x00, b'k', 0x00, b'e', 0x00, b't', 0x00, b'c', 0x00, b'h', 0x00,
    b'U', 0x00, b'p', 0x00, b' ', 0x00, b'M', 0x00, b'o', 0x00, b'd', 0x00, b'e', 0x00, b'l', 0x00,
];

pub(crate) const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

// resource-cap: MAX_VERSION_STRING_CHARS = 2
const MAX_VERSION_STRING_CHARS: usize = 64;

// resource-cap: MAX_THUMBNAIL_BYTES = 2
pub(crate) const MAX_THUMBNAIL_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MfcStringOutcome {
    Ok(String),
    Truncated,
    Malformed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkpPreamble {
    pub(crate) version: String,
    pub(crate) body_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreambleOutcome {
    Ok(SkpPreamble),
    Truncated,
    NotSkp,
}

pub(crate) enum OpenedKind<'a> {
    Classic {
        header: ClassicHeader,
        root: View<'a>,
    },
    Vff {
        header: VffHeader,
        snapshot: ArchiveSnapshot<'a>,
    },
}

pub(crate) struct OpenedSkp<'a> {
    pub(crate) preamble: SkpPreamble,
    pub(crate) kind: OpenedKind<'a>,
    pub(crate) losses: Vec<LossNote>,
}

impl OpenedSkp<'_> {
    pub(crate) const fn dialect(&self) -> SkpDialect {
        match self.kind {
            OpenedKind::Classic { .. } => SkpDialect::Classic,
            OpenedKind::Vff { .. } => SkpDialect::Vff,
        }
    }
}

pub(crate) fn read_mfc_utf16_string(view: &mut View<'_>, max_chars: usize) -> MfcStringOutcome {
    let Some(marker) = view.array::<3>() else {
        return MfcStringOutcome::Truncated;
    };
    if marker != MFC_UTF16_MARKER {
        return MfcStringOutcome::Malformed;
    }
    let Some(len_u8) = view.u8() else {
        return MfcStringOutcome::Truncated;
    };
    let char_count = if len_u8 < 0xFF {
        usize::from(len_u8)
    } else {
        let Some(len_u16) = view.u16_le() else {
            return MfcStringOutcome::Truncated;
        };
        if len_u16 < 0xFFFF {
            usize::from(len_u16)
        } else {
            let Some(len_u32) = view.u32_le() else {
                return MfcStringOutcome::Truncated;
            };
            index_from_u32(len_u32)
        }
    };
    if char_count > max_chars {
        return MfcStringOutcome::Malformed;
    }
    let Some(byte_len) = char_count.checked_mul(2) else {
        return MfcStringOutcome::Malformed;
    };
    if view.remaining() < byte_len {
        return MfcStringOutcome::Truncated;
    }
    let mut units = Vec::with_capacity(char_count);
    for _ in 0..char_count {
        let Some(unit) = view.u16_le() else {
            return MfcStringOutcome::Truncated;
        };
        units.push(unit);
    }
    match String::from_utf16(&units) {
        Ok(text) => MfcStringOutcome::Ok(text),
        Err(_) => MfcStringOutcome::Malformed,
    }
}

pub(crate) fn parse_preamble(root: View<'_>) -> PreambleOutcome {
    let mut cursor = root;
    let Some(magic) = cursor.array::<32>() else {
        return PreambleOutcome::NotSkp;
    };
    if magic != SKP_MAGIC_PREFIX {
        return PreambleOutcome::NotSkp;
    }
    let raw_version = match read_mfc_utf16_string(&mut cursor, MAX_VERSION_STRING_CHARS) {
        MfcStringOutcome::Ok(text) => text,
        MfcStringOutcome::Truncated => return PreambleOutcome::Truncated,
        MfcStringOutcome::Malformed => return PreambleOutcome::NotSkp,
    };
    let Some(inner) = raw_version
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    else {
        return PreambleOutcome::NotSkp;
    };
    if inner.is_empty()
        || !inner
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return PreambleOutcome::NotSkp;
    }
    PreambleOutcome::Ok(SkpPreamble {
        version: inner.to_owned(),
        body_offset: cursor.position(),
    })
}

pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let preamble = match parse_preamble(prefix) {
        PreambleOutcome::Ok(preamble) => preamble,
        PreambleOutcome::Truncated => return Confidence::Medium,
        PreambleOutcome::NotSkp => return Confidence::No,
    };
    let Some(after_preamble) = prefix.child(preamble.body_offset, prefix.end()) else {
        return Confidence::Medium;
    };
    if after_preamble.remaining() == 0 {
        return Confidence::Medium;
    }
    if vff::starts_with_vff_prefix(after_preamble) {
        return vff::detect_prefix(after_preamble);
    }
    classic::detect_prefix(after_preamble)
}

pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    match open(ctx, root) {
        Ok(_) => Ok(Confidence::High),
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(_) => Ok(Confidence::No),
    }
}

pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedSkp<'a>, CodecError> {
    let preamble = match parse_preamble(root) {
        PreambleOutcome::Ok(preamble) => preamble,
        PreambleOutcome::Truncated | PreambleOutcome::NotSkp => {
            return Err(CodecError::WrongFormat(
                "input does not open with a SketchUp Model header".into(),
            ));
        }
    };
    let after_preamble = root
        .child(preamble.body_offset, root.end())
        .ok_or_else(|| {
            CodecError::WrongFormat("SketchUp file ends immediately after version header".into())
        })?;
    if vff::is_vff_magic(after_preamble) {
        let header = vff::parse_header(after_preamble).ok_or_else(|| {
            CodecError::WrongFormat("SketchUp VFF header is truncated or invalid".into())
        })?;
        let zip_view = root.child(header.zip_offset, root.end()).ok_or_else(|| {
            CodecError::WrongFormat("SketchUp VFF embedded ZIP offset escapes input".into())
        })?;
        let snapshot = ArchiveSnapshot::new(ctx, zip_view).map_err(|error| match error {
            CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            CodecError::Io(io) => CodecError::Io(io),
            _ => CodecError::WrongFormat(
                "SketchUp VFF payload is not a readable embedded ZIP archive".into(),
            ),
        })?;
        let mut losses = Vec::new();
        if let Some(reason) = snapshot.recovery_reason() {
            losses.push(
                SkpLossCode::ContainerNoncanonical
                    .note(format!("VFF embedded ZIP directory recovered: {reason}")),
            );
        }
        return Ok(OpenedSkp {
            preamble,
            kind: OpenedKind::Vff { header, snapshot },
            losses,
        });
    }

    let header = classic::parse_header(after_preamble).ok_or_else(|| {
        CodecError::WrongFormat("input does not match classic SketchUp CVersionMap framing".into())
    })?;
    Ok(OpenedSkp {
        preamble,
        kind: OpenedKind::Classic { header, root },
        losses: Vec::new(),
    })
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(ctx, root)?;
    let dialect = opened.dialect();
    let mut losses = opened.losses;
    let mut declared = vec![(
        cadmpeg_core::nonblank_const!("skp_version"),
        opened.preamble.version.clone(),
    )];

    let (container_kind, entries) = match opened.kind {
        OpenedKind::Vff { header, snapshot } => {
            declared.push((
                cadmpeg_core::nonblank_const!("vff_major"),
                header.vff_major.to_string(),
            ));
            declared.push((
                cadmpeg_core::nonblank_const!("vff_minor"),
                header.vff_minor.to_string(),
            ));
            declared.push((
                cadmpeg_core::nonblank_const!("zip_offset"),
                header.zip_offset.to_string(),
            ));
            (
                ContainerKind::Zip,
                snapshot.container_entries(vff::entry_role),
            )
        }
        OpenedKind::Classic { header, root } => {
            let scan = classic::scan_structure(root, &header);
            if scan.version_map.capped {
                losses.push(SkpLossCode::VersionMapCapped.note(
                    "classic CVersionMap scan reached its local work cap; trailing classes omitted",
                ));
            } else if !scan.version_map.terminated {
                losses.push(SkpLossCode::VersionMapUnreadable.note(
                    "classic CVersionMap ended before reaching End-Of-Version-Map terminator",
                ));
            }
            if scan.version_map.entry_count > 0 {
                declared.push((
                    cadmpeg_core::nonblank_const!("version_map_entries"),
                    scan.version_map.entry_count.to_string(),
                ));
            }
            let header_size = header.version_map_offset.abs_diff(root.start());
            let mut entries = vec![ContainerEntry {
                name: "header".to_owned(),
                role: ContainerRole::Metadata,
                storage: EntryStorage::Verbatim {
                    label: VerbatimLabel::None,
                    size: VerbatimSize::Exact(u64_from_index(header_size)),
                },
                attributes: BTreeMap::new(),
            }];
            if scan.version_map.byte_len > 0 {
                entries.push(ContainerEntry {
                    name: "CVersionMap".to_owned(),
                    role: ContainerRole::Metadata,
                    storage: EntryStorage::Verbatim {
                        label: VerbatimLabel::None,
                        size: VerbatimSize::Exact(u64_from_index(scan.version_map.byte_len)),
                    },
                    attributes: BTreeMap::new(),
                });
            }
            if let classic::ClassicThumbnail::Png(png) = scan.thumbnail {
                entries.push(ContainerEntry {
                    name: "CDib".to_owned(),
                    role: ContainerRole::PreviewImage,
                    storage: EntryStorage::Verbatim {
                        label: VerbatimLabel::None,
                        size: VerbatimSize::Exact(u64_from_index(png.window().len())),
                    },
                    attributes: BTreeMap::new(),
                });
            }
            let model_size = root.end().abs_diff(scan.model_offset);
            entries.push(ContainerEntry {
                name: "model_stream".to_owned(),
                role: ContainerRole::ModelData,
                storage: EntryStorage::Verbatim {
                    label: VerbatimLabel::None,
                    size: VerbatimSize::Exact(u64_from_index(model_size)),
                },
                attributes: BTreeMap::new(),
            });
            (ContainerKind::Flat, entries)
        }
    };

    Ok(ContainerSummary::classified(
        dialect::layers(dialect, declared),
        container_kind,
        entries,
        losses,
        Vec::new(),
    ))
}

pub(crate) fn insert_attribute(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}

pub(crate) fn format_hex_16(bytes: [u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(32);
    for byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0F)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{
        format_hex_16, parse_preamble, read_mfc_utf16_string, MfcStringOutcome, PreambleOutcome,
    };
    use crate::test_support::{push_mfc_utf16, skp_preamble};

    #[test]
    fn reads_short_and_extended_mfc_utf16_strings() {
        let mut bytes = Vec::new();
        push_mfc_utf16(&mut bytes, "SketchUp");
        let mut view = View::over_retained(&bytes);
        assert_eq!(
            read_mfc_utf16_string(&mut view, 64),
            MfcStringOutcome::Ok("SketchUp".to_owned())
        );

        let long = "a".repeat(300);
        let mut long_bytes = Vec::new();
        push_mfc_utf16(&mut long_bytes, &long);
        let mut long_view = View::over_retained(&long_bytes);
        assert_eq!(
            read_mfc_utf16_string(&mut long_view, 512),
            MfcStringOutcome::Ok(long)
        );
    }

    #[test]
    fn rejects_invalid_and_oversized_mfc_strings() {
        let bytes = [0xFF, 0xFE, 0xFF, 0x05, b'A', 0x00];
        let mut truncated = View::over_retained(&bytes);
        assert_eq!(
            read_mfc_utf16_string(&mut truncated, 16),
            MfcStringOutcome::Truncated
        );

        let bad_marker = [0x00, 0x01, 0x02, 0x01, b'A', 0x00];
        let mut malformed = View::over_retained(&bad_marker);
        assert_eq!(
            read_mfc_utf16_string(&mut malformed, 16),
            MfcStringOutcome::Malformed
        );

        let mut capped_bytes = Vec::new();
        push_mfc_utf16(&mut capped_bytes, "12345");
        let mut capped = View::over_retained(&capped_bytes);
        assert_eq!(
            read_mfc_utf16_string(&mut capped, 4),
            MfcStringOutcome::Malformed
        );
    }

    #[test]
    fn parses_valid_and_rejects_malformed_preambles() {
        let bytes = skp_preamble("23.2.0");
        let PreambleOutcome::Ok(preamble) = parse_preamble(View::over_retained(&bytes)) else {
            panic!("valid preamble should parse");
        };
        assert_eq!(preamble.version, "23.2.0");
        assert_eq!(preamble.body_offset, bytes.len());

        let truncated = &bytes[..36];
        assert_eq!(
            parse_preamble(View::over_retained(truncated)),
            PreambleOutcome::Truncated
        );

        let mut bad_ver = Vec::new();
        push_mfc_utf16(&mut bad_ver, "SketchUp Model");
        push_mfc_utf16(&mut bad_ver, "23.2.0");
        assert_eq!(
            parse_preamble(View::over_retained(&bad_ver)),
            PreambleOutcome::NotSkp
        );
    }

    #[test]
    fn formats_sixteen_byte_guid_as_lowercase_hex() {
        let guid = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54,
            0x32, 0x10,
        ];
        assert_eq!(format_hex_16(guid), "0123456789abcdeffedcba9876543210");
    }
}
