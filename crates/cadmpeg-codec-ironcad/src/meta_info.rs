// SPDX-License-Identifier: Apache-2.0
//! The `MetaInfo` stream (`ironcad.md` §1.11).

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::CadIr;

use crate::container::{self, Spare};

pub(crate) const META_INFO: &str = "MetaInfo";

const HEADER_LEN: usize = 20;
const EXPECTED_VERSION: u32 = 46;
const EXPECTED_FORMAT: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MetaInfoRecord {
    pub(crate) version: u32,
    pub(crate) word_1: u32,
    pub(crate) format: u32,
    pub(crate) flag: u32,
    pub(crate) word_4: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MetaInfoError {
    UnexpectedLength { actual: usize },
    UnsupportedVersion(u32),
    UnsupportedFormat(u32),
    UnexpectedFlag(u32),
}

impl std::fmt::Display for MetaInfoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnexpectedLength { actual } => {
                write!(f, "expected {HEADER_LEN} bytes, found {actual}")
            }
            Self::UnsupportedVersion(version) => {
                write!(f, "header version {version} is not recognized")
            }
            Self::UnsupportedFormat(format) => {
                write!(f, "header format {format} is not recognized")
            }
            Self::UnexpectedFlag(flag) => {
                write!(f, "flag word {flag} is not 0 or 1")
            }
        }
    }
}

/// Validates and admits an optional `MetaInfo` stream into source attributes
/// under the remaining optional retained-byte budget. Any other length,
/// version, format, or flag stays undecoded with `ironcad/scene.decode-pending`.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    ir: &mut CadIr,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    let Some(source) = ir.source.as_mut() else {
        return Ok(());
    };
    let attributes = &mut source.attributes;
    container::spare_stream(ctx, snapshot, META_INFO, spare, |stream| {
        let record = match parse(stream) {
            Ok(record) => record,
            Err(error) => return Ok(Err(error.to_string())),
        };
        let entries = [
            ("metainfo_version", record.version.to_string()),
            ("metainfo_word_1", record.word_1.to_string()),
            ("metainfo_format", record.format.to_string()),
            ("metainfo_flag", record.flag.to_string()),
            ("metainfo_word_4", record.word_4.to_string()),
        ];
        Ok(container::admit_source_attributes(
            ctx,
            attributes,
            &entries,
            "admit IronCAD meta info header",
            "its metadata header",
        ))
    })?;
    Ok(())
}

pub(crate) fn parse(stream: View<'_>) -> Result<MetaInfoRecord, MetaInfoError> {
    let bytes = stream.window();
    if bytes.len() != HEADER_LEN {
        return Err(MetaInfoError::UnexpectedLength {
            actual: bytes.len(),
        });
    }
    let version = View::u32_le_at(bytes, 0).ok_or(MetaInfoError::UnexpectedLength {
        actual: bytes.len(),
    })?;
    let word_1 = View::u32_le_at(bytes, 4).ok_or(MetaInfoError::UnexpectedLength {
        actual: bytes.len(),
    })?;
    let format = View::u32_le_at(bytes, 8).ok_or(MetaInfoError::UnexpectedLength {
        actual: bytes.len(),
    })?;
    let flag = View::u32_le_at(bytes, 12).ok_or(MetaInfoError::UnexpectedLength {
        actual: bytes.len(),
    })?;
    let word_4 = View::u32_le_at(bytes, 16).ok_or(MetaInfoError::UnexpectedLength {
        actual: bytes.len(),
    })?;
    if version != EXPECTED_VERSION {
        return Err(MetaInfoError::UnsupportedVersion(version));
    }
    if format != EXPECTED_FORMAT {
        return Err(MetaInfoError::UnsupportedFormat(format));
    }
    if flag > 1 {
        return Err(MetaInfoError::UnexpectedFlag(flag));
    }
    Ok(MetaInfoRecord {
        version,
        word_1,
        format,
        flag,
        word_4,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{parse, MetaInfoError, MetaInfoRecord};

    fn header(words: [u32; 5]) -> Vec<u8> {
        words.into_iter().flat_map(u32::to_le_bytes).collect()
    }

    #[test]
    fn valid_metainfo_headers_parse_with_either_flag() {
        assert_eq!(
            parse(View::over_retained(&header([46, 100, 2, 0, 20]))),
            Ok(MetaInfoRecord {
                version: 46,
                word_1: 100,
                format: 2,
                flag: 0,
                word_4: 20,
            })
        );
        assert_eq!(
            parse(View::over_retained(&header([46, 250, 2, 1, 75]))),
            Ok(MetaInfoRecord {
                version: 46,
                word_1: 250,
                format: 2,
                flag: 1,
                word_4: 75,
            })
        );
    }

    #[test]
    fn invalid_metainfo_headers_fail_closed() {
        assert_eq!(
            parse(View::over_retained(&[0; 16])),
            Err(MetaInfoError::UnexpectedLength { actual: 16 })
        );
        let mut trailing = header([46, 10, 2, 0, 5]);
        trailing.push(0);
        assert_eq!(
            parse(View::over_retained(&trailing)),
            Err(MetaInfoError::UnexpectedLength { actual: 21 })
        );
        assert_eq!(
            parse(View::over_retained(&header([45, 10, 2, 0, 5]))),
            Err(MetaInfoError::UnsupportedVersion(45))
        );
        assert_eq!(
            parse(View::over_retained(&header([46, 10, 3, 0, 5]))),
            Err(MetaInfoError::UnsupportedFormat(3))
        );
        assert_eq!(
            parse(View::over_retained(&header([46, 10, 2, 2, 5]))),
            Err(MetaInfoError::UnexpectedFlag(2))
        );
    }
}
