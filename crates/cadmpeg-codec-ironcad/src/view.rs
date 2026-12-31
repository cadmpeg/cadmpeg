// SPDX-License-Identifier: Apache-2.0
//! The `View` stream (`ironcad.md` §1.10).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::CadIr;

use crate::container::{self, Spare};

pub(crate) const VIEW: &str = "View";

const LEGACY_LEN: usize = 82;
const MODERN_LEN: usize = 98;

const LEGACY_VERSION_5: u32 = 0x0501;
const LEGACY_VERSION_6: u32 = 0x0601;
const MODERN_VERSION: u32 = 0x0b01;

const MODERN_EXTRA_WORD: u32 = 1;
const MODERN_FLAGS_HIGH: u32 = 0xffff_ffff;
const SENTINEL_FLAG: u8 = 1;
const MARKER_A: u32 = 1;
const MARKER_B: u32 = 4;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ViewRecord {
    pub(crate) version: u32,
    pub(crate) header_words: [u32; 2],
    pub(crate) display_flags: u32,
    pub(crate) parameters: [f64; 5],
    pub(crate) trailer: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewError {
    ShortHeader,
    UnsupportedVersion(u32),
    UnexpectedLength { expected: usize, actual: usize },
    NonZeroReserved,
    UnexpectedField(&'static str),
    NonFiniteParameter(usize),
}

impl std::fmt::Display for ViewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ShortHeader => f.write_str("the stream is shorter than the version header"),
            Self::UnsupportedVersion(version) => {
                write!(f, "header version {version:#06x} is not recognized")
            }
            Self::UnexpectedLength { expected, actual } => {
                write!(
                    f,
                    "expected {expected} bytes for a view record, found {actual}"
                )
            }
            Self::NonZeroReserved => f.write_str("a reserved region of the view record is nonzero"),
            Self::UnexpectedField(field) => write!(f, "unexpected {field} value"),
            Self::NonFiniteParameter(index) => {
                write!(f, "view parameter {index} is not finite")
            }
        }
    }
}

/// Validates and admits an optional `View` stream into source attributes under
/// the remaining optional retained-byte budget. Any unrecognized version,
/// unexpected length, nonzero reserved region, sentinel mismatch, or
/// non-finite parameter stays undecoded with `ironcad/scene.decode-pending`.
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
    container::spare_stream(ctx, snapshot, VIEW, spare, |stream| {
        let record = match parse(stream) {
            Ok(record) => record,
            Err(error) => return Ok(Err(error.to_string())),
        };
        let entries = [
            ("view_version", format!("0x{:04x}", record.version)),
            (
                "view_header_words",
                format!("{},{}", record.header_words[0], record.header_words[1]),
            ),
            (
                "view_display_flags",
                format!("0x{:08x}", record.display_flags),
            ),
            ("view_parameters", format_parameters(&record.parameters)),
            ("view_trailer", record.trailer.to_string()),
        ];
        Ok(container::admit_source_attributes(
            ctx,
            attributes,
            &entries,
            "admit IronCAD view settings",
            "its view settings",
        ))
    })?;
    Ok(())
}

pub(crate) fn parse(stream: View<'_>) -> Result<ViewRecord, ViewError> {
    let bytes = stream.window();
    let version = View::u32_le_at(bytes, 0).ok_or(ViewError::ShortHeader)?;
    match version {
        LEGACY_VERSION_5 | LEGACY_VERSION_6 => parse_legacy(bytes, version),
        MODERN_VERSION => parse_modern(bytes, version),
        other => Err(ViewError::UnsupportedVersion(other)),
    }
}

fn parse_legacy(bytes: &[u8], version: u32) -> Result<ViewRecord, ViewError> {
    if bytes.len() != LEGACY_LEN {
        return Err(ViewError::UnexpectedLength {
            expected: LEGACY_LEN,
            actual: bytes.len(),
        });
    }
    let header_word_0 = read_u32(bytes, 4)?;
    let header_word_1 = read_u32(bytes, 8)?;
    let display_flags = read_u32(bytes, 12)?;
    parse_body(
        bytes,
        version,
        [header_word_0, header_word_1],
        display_flags,
        16,
    )
}

fn parse_modern(bytes: &[u8], version: u32) -> Result<ViewRecord, ViewError> {
    if bytes.len() != MODERN_LEN {
        return Err(ViewError::UnexpectedLength {
            expected: MODERN_LEN,
            actual: bytes.len(),
        });
    }
    let header_word_0 = read_u32(bytes, 4)?;
    require_u32(bytes, 8, MODERN_EXTRA_WORD, "header flag 0")?;
    require_u32(bytes, 12, MODERN_EXTRA_WORD, "header flag 1")?;
    require_u32(bytes, 16, MODERN_EXTRA_WORD, "header flag 2")?;
    let header_word_1 = read_u32(bytes, 20)?;
    let display_flags = read_u32(bytes, 24)?;
    require_u32(bytes, 28, MODERN_FLAGS_HIGH, "display flags high word")?;
    parse_body(
        bytes,
        version,
        [header_word_0, header_word_1],
        display_flags,
        32,
    )
}

fn parse_body(
    bytes: &[u8],
    version: u32,
    header_words: [u32; 2],
    display_flags: u32,
    reserved_offset: usize,
) -> Result<ViewRecord, ViewError> {
    let at = |delta: usize| {
        reserved_offset
            .checked_add(delta)
            .ok_or(ViewError::ShortHeader)
    };
    if read_u32(bytes, reserved_offset)? != 0 {
        return Err(ViewError::NonZeroReserved);
    }
    if bytes.get(at(4)?).copied() != Some(SENTINEL_FLAG) {
        return Err(ViewError::UnexpectedField("leading flag"));
    }
    let param_0 = read_finite_f64(bytes, at(5)?, 0)?;
    require_u32(bytes, at(13)?, MARKER_A, "marker word A")?;
    require_u32(bytes, at(17)?, MARKER_B, "marker word B")?;
    let param_1 = read_finite_f64(bytes, at(21)?, 1)?;
    let param_2 = read_finite_f64(bytes, at(29)?, 2)?;
    let param_3 = read_finite_f64(bytes, at(37)?, 3)?;
    let param_4 = read_finite_f64(bytes, at(45)?, 4)?;
    if bytes.get(at(53)?).copied() != Some(SENTINEL_FLAG) {
        return Err(ViewError::UnexpectedField("trailing flag"));
    }
    let tail_zero = View::u64_le_at(bytes, at(54)?).ok_or(ViewError::ShortHeader)?;
    if tail_zero != 0 {
        return Err(ViewError::NonZeroReserved);
    }
    let trailer = read_u32(bytes, at(62)?)?;
    Ok(ViewRecord {
        version,
        header_words,
        display_flags,
        parameters: [param_0, param_1, param_2, param_3, param_4],
        trailer,
    })
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, ViewError> {
    View::u32_le_at(bytes, offset).ok_or(ViewError::ShortHeader)
}

fn require_u32(
    bytes: &[u8],
    offset: usize,
    expected: u32,
    field: &'static str,
) -> Result<(), ViewError> {
    if read_u32(bytes, offset)? == expected {
        Ok(())
    } else {
        Err(ViewError::UnexpectedField(field))
    }
}

fn read_finite_f64(bytes: &[u8], offset: usize, index: usize) -> Result<f64, ViewError> {
    let value = View::f64_le_at(bytes, offset).ok_or(ViewError::ShortHeader)?;
    if !value.is_finite() {
        return Err(ViewError::NonFiniteParameter(index));
    }
    Ok(if value == 0.0 { 0.0 } else { value })
}

fn format_parameters(params: &[f64; 5]) -> String {
    format!(
        "{},{},{},{},{}",
        params[0], params[1], params[2], params[3], params[4]
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{
        parse, ViewError, ViewRecord, LEGACY_LEN, LEGACY_VERSION_5, LEGACY_VERSION_6, MODERN_LEN,
        MODERN_VERSION,
    };

    fn legacy_view(version: u32) -> Vec<u8> {
        let mut out = vec![0_u8; LEGACY_LEN];
        out[0..4].copy_from_slice(&version.to_le_bytes());
        out[4..8].copy_from_slice(&6_u32.to_le_bytes());
        out[8..12].copy_from_slice(&1_u32.to_le_bytes());
        out[12..16].copy_from_slice(&0x1234_5678_u32.to_le_bytes());
        out[20] = 1;
        out[21..29].copy_from_slice(&1.0_f64.to_le_bytes());
        out[29..33].copy_from_slice(&1_u32.to_le_bytes());
        out[33..37].copy_from_slice(&4_u32.to_le_bytes());
        out[37..45].copy_from_slice(&0.5_f64.to_le_bytes());
        out[45..53].copy_from_slice(&1.5_f64.to_le_bytes());
        out[53..61].copy_from_slice(&(-0.0_f64).to_le_bytes());
        out[61..69].copy_from_slice(&2.0_f64.to_le_bytes());
        out[69] = 1;
        out[78..82].copy_from_slice(&7_u32.to_le_bytes());
        out
    }

    fn modern_view() -> Vec<u8> {
        let mut out = vec![0_u8; MODERN_LEN];
        out[0..4].copy_from_slice(&MODERN_VERSION.to_le_bytes());
        out[4..8].copy_from_slice(&6_u32.to_le_bytes());
        out[8..12].copy_from_slice(&1_u32.to_le_bytes());
        out[12..16].copy_from_slice(&1_u32.to_le_bytes());
        out[16..20].copy_from_slice(&1_u32.to_le_bytes());
        out[20..24].copy_from_slice(&33_u32.to_le_bytes());
        out[24..28].copy_from_slice(&0x89ab_cdef_u32.to_le_bytes());
        out[28..32].copy_from_slice(&0xffff_ffff_u32.to_le_bytes());
        out[36] = 1;
        out[37..45].copy_from_slice(&1.0_f64.to_le_bytes());
        out[45..49].copy_from_slice(&1_u32.to_le_bytes());
        out[49..53].copy_from_slice(&4_u32.to_le_bytes());
        out[53..61].copy_from_slice(&0.25_f64.to_le_bytes());
        out[61..69].copy_from_slice(&1.0_f64.to_le_bytes());
        out[69..77].copy_from_slice(&0.125_f64.to_le_bytes());
        out[77..85].copy_from_slice(&1.0_f64.to_le_bytes());
        out[85] = 1;
        out[94..98].copy_from_slice(&42_u32.to_le_bytes());
        out
    }

    #[test]
    fn legacy_and_modern_view_records_parse_cleanly() {
        for version in [LEGACY_VERSION_5, LEGACY_VERSION_6] {
            let parsed = parse(View::over_retained(&legacy_view(version))).unwrap();
            assert_eq!(
                parsed,
                ViewRecord {
                    version,
                    header_words: [6, 1],
                    display_flags: 0x1234_5678,
                    parameters: [1.0, 0.5, 1.5, 0.0, 2.0],
                    trailer: 7,
                }
            );
            assert!(parsed.parameters[3].is_sign_positive());
        }

        let modern = parse(View::over_retained(&modern_view())).unwrap();
        assert_eq!(
            modern,
            ViewRecord {
                version: MODERN_VERSION,
                header_words: [6, 33],
                display_flags: 0x89ab_cdef,
                parameters: [1.0, 0.25, 1.0, 0.125, 1.0],
                trailer: 42,
            }
        );
    }

    #[test]
    fn malformed_view_records_fail_closed() {
        assert_eq!(
            parse(View::over_retained(&[1, 6])),
            Err(ViewError::ShortHeader)
        );

        let mut bad_ver = modern_view();
        bad_ver[0..4].copy_from_slice(&0x0c01_u32.to_le_bytes());
        assert_eq!(
            parse(View::over_retained(&bad_ver)),
            Err(ViewError::UnsupportedVersion(0x0c01))
        );

        let mut trailing = modern_view();
        trailing.push(0);
        assert_eq!(
            parse(View::over_retained(&trailing)),
            Err(ViewError::UnexpectedLength {
                expected: MODERN_LEN,
                actual: MODERN_LEN + 1,
            })
        );

        let mut short_legacy = legacy_view(LEGACY_VERSION_6);
        short_legacy.pop();
        assert_eq!(
            parse(View::over_retained(&short_legacy)),
            Err(ViewError::UnexpectedLength {
                expected: LEGACY_LEN,
                actual: LEGACY_LEN - 1,
            })
        );

        let mut nonzero_reserved = legacy_view(LEGACY_VERSION_6);
        nonzero_reserved[16] = 1;
        assert_eq!(
            parse(View::over_retained(&nonzero_reserved)),
            Err(ViewError::NonZeroReserved)
        );

        let mut bad_tail_reserved = modern_view();
        bad_tail_reserved[86] = 1;
        assert_eq!(
            parse(View::over_retained(&bad_tail_reserved)),
            Err(ViewError::NonZeroReserved)
        );

        let mut bad_flag = modern_view();
        bad_flag[36] = 0;
        assert_eq!(
            parse(View::over_retained(&bad_flag)),
            Err(ViewError::UnexpectedField("leading flag"))
        );

        let mut bad_marker = legacy_view(LEGACY_VERSION_6);
        bad_marker[33..37].copy_from_slice(&5_u32.to_le_bytes());
        assert_eq!(
            parse(View::over_retained(&bad_marker)),
            Err(ViewError::UnexpectedField("marker word B"))
        );

        let mut bad_flags_hi = modern_view();
        bad_flags_hi[28..32].copy_from_slice(&0_u32.to_le_bytes());
        assert_eq!(
            parse(View::over_retained(&bad_flags_hi)),
            Err(ViewError::UnexpectedField("display flags high word"))
        );

        let mut bad_param = modern_view();
        bad_param[53..61].copy_from_slice(&f64::NAN.to_le_bytes());
        assert_eq!(
            parse(View::over_retained(&bad_param)),
            Err(ViewError::NonFiniteParameter(1))
        );
    }
}
