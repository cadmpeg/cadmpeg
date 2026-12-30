// SPDX-License-Identifier: Apache-2.0
//! The `Animation` stream (`ironcad.md` §1.9).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::container::{self, Spare};
use crate::placement::NAME_MARKER;

pub(crate) const ANIMATION: &str = "Animation";

const LEGACY_LEN: usize = 142;
const MODERN_LEN: usize = 214;

const LEGACY_VERSION_3: u32 = 3;
const LEGACY_VERSION_4: u32 = 4;
const MODERN_VERSION: u32 = 7;

const DEFAULT_START: f64 = 1.0;
const MODE_EMPTY: u32 = 2;
const MODERN_FLAG_ONE: u32 = 1;
const MODERN_WORD: u32 = 4096;
const FPS_STEP_TOLERANCE: f64 = 1.0e-12;

/// Animation container CLSID `{0002C51D-0000-0000-C000-000000000046}`.
const ANIMATION_CLSID: [u8; 16] = [
    0x1d, 0xc5, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// Fixed identifier stored in the modern empty animation header.
const MODERN_HEADER_GUID: [u8; 16] = [
    0xf8, 0x78, 0xd9, 0x96, 0x08, 0x5c, 0xdb, 0x4d, 0x8f, 0xb8, 0x51, 0x41, 0x64, 0x57, 0x1d, 0xce,
];

const LEGACY_NAME: &[u8] = b"\x09Animation";

const MODERN_NAME: [u8; 22] = [
    NAME_MARKER[0],
    NAME_MARKER[1],
    NAME_MARKER[2],
    9,
    b'A',
    0,
    b'n',
    0,
    b'i',
    0,
    b'm',
    0,
    b'a',
    0,
    b't',
    0,
    b'i',
    0,
    b'o',
    0,
    b'n',
    0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnimationError {
    ShortHeader,
    UnsupportedVersion(u32),
    UnexpectedLength { expected: usize, actual: usize },
    InvalidTiming,
    NonZeroReserved,
    UnexpectedField(&'static str),
}

impl std::fmt::Display for AnimationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ShortHeader => f.write_str("the stream is shorter than the version header"),
            Self::UnsupportedVersion(version) => {
                write!(f, "header version {version} is not recognized")
            }
            Self::UnexpectedLength { expected, actual } => {
                write!(
                    f,
                    "expected {expected} bytes for an empty animation container, found {actual}"
                )
            }
            Self::InvalidTiming => {
                f.write_str("the stored duration, frame rate, or frame step is inconsistent")
            }
            Self::NonZeroReserved => {
                f.write_str("a reserved region of the animation header is nonzero")
            }
            Self::UnexpectedField(field) => write!(f, "unexpected {field} value"),
        }
    }
}

/// Checks an optional `Animation` stream. A legacy (142-byte, version `3` or
/// `4`) or modern (214-byte, version `7`) default container holds no animation
/// tracks or keyframes and is admitted without loss; any other form stays
/// undecoded with `ironcad/scene.decode-pending`.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    container::spare_stream(ctx, snapshot, ANIMATION, spare, |stream| {
        Ok(check(stream).map_err(|error| error.to_string()))
    })?;
    Ok(())
}

pub(crate) fn check(stream: View<'_>) -> Result<(), AnimationError> {
    let bytes = stream.window();
    let version = View::u32_le_at(bytes, 0).ok_or(AnimationError::ShortHeader)?;
    match version {
        LEGACY_VERSION_3 | LEGACY_VERSION_4 => check_legacy(bytes),
        MODERN_VERSION => check_modern(bytes),
        other => Err(AnimationError::UnsupportedVersion(other)),
    }
}

fn check_timing(bytes: &[u8]) -> Result<f64, AnimationError> {
    let duration = View::f64_le_at(bytes, 4).ok_or(AnimationError::InvalidTiming)?;
    let fps = View::f64_le_at(bytes, 20).ok_or(AnimationError::InvalidTiming)?;
    let step = View::f64_le_at(bytes, 28).ok_or(AnimationError::InvalidTiming)?;
    if !duration.is_finite()
        || duration <= 0.0
        || !fps.is_finite()
        || fps <= 0.0
        || !step.is_finite()
        || step <= 0.0
        || (fps * step - 1.0).abs() > FPS_STEP_TOLERANCE
    {
        return Err(AnimationError::InvalidTiming);
    }
    Ok(duration)
}

fn require_zero(bytes: &[u8], start: usize, end: usize) -> Result<(), AnimationError> {
    let slice = bytes.get(start..end).ok_or(AnimationError::ShortHeader)?;
    if slice.iter().all(|&byte| byte == 0) {
        Ok(())
    } else {
        Err(AnimationError::NonZeroReserved)
    }
}

fn require_bytes(
    bytes: &[u8],
    start: usize,
    expected: &[u8],
    field: &'static str,
) -> Result<(), AnimationError> {
    let end = start
        .checked_add(expected.len())
        .ok_or(AnimationError::UnexpectedField(field))?;
    if bytes.get(start..end) == Some(expected) {
        Ok(())
    } else {
        Err(AnimationError::UnexpectedField(field))
    }
}

fn require_u32(
    bytes: &[u8],
    offset: usize,
    expected: u32,
    field: &'static str,
) -> Result<(), AnimationError> {
    if View::u32_le_at(bytes, offset) == Some(expected) {
        Ok(())
    } else {
        Err(AnimationError::UnexpectedField(field))
    }
}

fn require_range(bytes: &[u8], offset: usize, duration: f64) -> Result<(), AnimationError> {
    let start = View::f64_le_at(bytes, offset).ok_or(AnimationError::InvalidTiming)?;
    let end = offset
        .checked_add(8)
        .and_then(|at| View::f64_le_at(bytes, at))
        .ok_or(AnimationError::InvalidTiming)?;
    if start.to_bits() == DEFAULT_START.to_bits() && end.to_bits() == duration.to_bits() {
        Ok(())
    } else {
        Err(AnimationError::InvalidTiming)
    }
}

fn check_legacy(bytes: &[u8]) -> Result<(), AnimationError> {
    if bytes.len() != LEGACY_LEN {
        return Err(AnimationError::UnexpectedLength {
            expected: LEGACY_LEN,
            actual: bytes.len(),
        });
    }
    let duration = check_timing(bytes)?;
    require_zero(bytes, 36, 52)?;
    require_u32(bytes, 52, MODE_EMPTY, "mode")?;
    require_zero(bytes, 56, 72)?;
    require_range(bytes, 72, duration)?;
    require_zero(bytes, 88, 100)?;
    // Bytes 12..20 hold uninitialized padding and bytes 100..104 hold an opaque pointer word.
    require_bytes(bytes, 104, &ANIMATION_CLSID, "class identifier")?;
    require_zero(bytes, 120, 132)?;
    require_bytes(bytes, 132, LEGACY_NAME, "name")?;
    Ok(())
}

fn check_modern(bytes: &[u8]) -> Result<(), AnimationError> {
    if bytes.len() != MODERN_LEN {
        return Err(AnimationError::UnexpectedLength {
            expected: MODERN_LEN,
            actual: bytes.len(),
        });
    }
    let duration = check_timing(bytes)?;
    require_zero(bytes, 36, 60)?;
    require_u32(bytes, 60, MODERN_FLAG_ONE, "header flag")?;
    require_bytes(bytes, 64, &MODERN_HEADER_GUID, "header identifier")?;
    require_zero(bytes, 80, 88)?;
    require_u32(bytes, 88, MODERN_WORD, "header word")?;
    require_u32(bytes, 92, 0, "reserved word")?;
    require_u32(bytes, 96, MODE_EMPTY, "mode")?;
    require_zero(bytes, 100, 116)?;
    require_range(bytes, 116, duration)?;
    require_zero(bytes, 132, 144)?;
    require_u32(bytes, 144, MODERN_FLAG_ONE, "object flag")?;
    require_bytes(bytes, 148, &ANIMATION_CLSID, "class identifier")?;
    require_zero(bytes, 164, 176)?;
    require_bytes(bytes, 176, &MODERN_NAME, "name")?;
    require_zero(bytes, 198, 214)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{
        check, AnimationError, ANIMATION_CLSID, LEGACY_LEN, LEGACY_NAME, LEGACY_VERSION_3,
        LEGACY_VERSION_4, MODERN_HEADER_GUID, MODERN_LEN, MODERN_NAME, MODERN_VERSION,
    };

    fn legacy_stream(version: u32) -> Vec<u8> {
        let mut out = vec![0_u8; LEGACY_LEN];
        out[0..4].copy_from_slice(&version.to_le_bytes());
        out[4..12].copy_from_slice(&300.0_f64.to_le_bytes());
        out[12..20].copy_from_slice(&[0xcd; 8]);
        out[20..28].copy_from_slice(&15.0_f64.to_le_bytes());
        out[28..36].copy_from_slice(&(1.0_f64 / 15.0).to_le_bytes());
        out[52..56].copy_from_slice(&2_u32.to_le_bytes());
        out[72..80].copy_from_slice(&1.0_f64.to_le_bytes());
        out[80..88].copy_from_slice(&300.0_f64.to_le_bytes());
        out[100..104].copy_from_slice(&0x0123_4568_u32.to_le_bytes());
        out[104..120].copy_from_slice(&ANIMATION_CLSID);
        out[132..142].copy_from_slice(LEGACY_NAME);
        out
    }

    fn modern_stream() -> Vec<u8> {
        let mut out = vec![0_u8; MODERN_LEN];
        out[0..4].copy_from_slice(&MODERN_VERSION.to_le_bytes());
        out[4..12].copy_from_slice(&300.0_f64.to_le_bytes());
        out[20..28].copy_from_slice(&30.0_f64.to_le_bytes());
        out[28..36].copy_from_slice(&(1.0_f64 / 30.0).to_le_bytes());
        out[60..64].copy_from_slice(&1_u32.to_le_bytes());
        out[64..80].copy_from_slice(&MODERN_HEADER_GUID);
        out[88..92].copy_from_slice(&4096_u32.to_le_bytes());
        out[96..100].copy_from_slice(&2_u32.to_le_bytes());
        out[116..124].copy_from_slice(&1.0_f64.to_le_bytes());
        out[124..132].copy_from_slice(&300.0_f64.to_le_bytes());
        out[144..148].copy_from_slice(&1_u32.to_le_bytes());
        out[148..164].copy_from_slice(&ANIMATION_CLSID);
        out[176..198].copy_from_slice(&MODERN_NAME);
        out
    }

    #[test]
    fn empty_legacy_and_modern_animation_streams_are_admitted() {
        assert_eq!(
            check(View::over_retained(&legacy_stream(LEGACY_VERSION_3))),
            Ok(())
        );
        assert_eq!(
            check(View::over_retained(&legacy_stream(LEGACY_VERSION_4))),
            Ok(())
        );
        assert_eq!(check(View::over_retained(&modern_stream())), Ok(()));
    }

    #[test]
    fn malformed_or_populated_animation_streams_are_refused() {
        assert_eq!(
            check(View::over_retained(&[4, 0])),
            Err(AnimationError::ShortHeader)
        );
        let mut unknown = modern_stream();
        unknown[0..4].copy_from_slice(&8_u32.to_le_bytes());
        assert_eq!(
            check(View::over_retained(&unknown)),
            Err(AnimationError::UnsupportedVersion(8))
        );

        let mut extended = modern_stream();
        extended.push(0);
        assert_eq!(
            check(View::over_retained(&extended)),
            Err(AnimationError::UnexpectedLength {
                expected: MODERN_LEN,
                actual: MODERN_LEN + 1,
            })
        );

        let mut bad_step = legacy_stream(LEGACY_VERSION_4);
        bad_step[28..36].copy_from_slice(&0.5_f64.to_le_bytes());
        assert_eq!(
            check(View::over_retained(&bad_step)),
            Err(AnimationError::InvalidTiming)
        );

        let mut bad_end = modern_stream();
        bad_end[124..132].copy_from_slice(&600.0_f64.to_le_bytes());
        assert_eq!(
            check(View::over_retained(&bad_end)),
            Err(AnimationError::InvalidTiming)
        );

        let mut nonzero = modern_stream();
        nonzero[200] = 1;
        assert_eq!(
            check(View::over_retained(&nonzero)),
            Err(AnimationError::NonZeroReserved)
        );

        let mut bad_clsid = legacy_stream(LEGACY_VERSION_4);
        bad_clsid[104] ^= 0xff;
        assert_eq!(
            check(View::over_retained(&bad_clsid)),
            Err(AnimationError::UnexpectedField("class identifier"))
        );

        let mut bad_name = modern_stream();
        bad_name[180] = b'B';
        assert_eq!(
            check(View::over_retained(&bad_name)),
            Err(AnimationError::UnexpectedField("name"))
        );
    }
}
