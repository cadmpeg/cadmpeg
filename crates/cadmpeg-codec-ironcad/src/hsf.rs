// SPDX-License-Identifier: Apache-2.0
//! Header validation and metadata extraction for the `HSF` stream
//! (`ironcad.md` §1.12).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_container::compression::inflate_zlib_member_owned;
use cadmpeg_core::bytes::take_at;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::CadIr;

use crate::container::{self, Spare};

pub(crate) const HSF: &str = "HSF";

const WRAPPER_LEN: usize = 12;
const WRAPPER_VERSION: u32 = 11;
const VERSION_LINE: &[u8] = b";; HSF V21.00 \n";
const VERSION_VALUE: &str = "V21.00";
const OPCODE_FILE_INFO: u8 = b'I';
const FILE_INFO_FLAGS: u32 = 12;
const OPCODE_BOUNDING_INFO: u8 = b'B';
const BOUNDING_FLAGS: u16 = 0;
const OPCODE_START_COMPRESSION: u8 = b'Z';
const TERMINATION_TAIL: [u8; 4] = [0x29, 0x01, 0x01, 0x7a];
const STREAM_TRAILER: [u8; 1] = [0x00];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HsfHeader {
    pub(crate) version: &'static str,
    pub(crate) bounds_min_m: [f32; 3],
    pub(crate) bounds_max_m: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HsfError {
    ShortHeader,
    UnsupportedWrapperVersion(u32),
    LengthMismatch { declared: u64, actual: usize },
    NonZeroWrapperReserved,
    UnsupportedVersionLine,
    UnexpectedOpcode(&'static str),
    UnexpectedField(&'static str),
    InvalidBounds,
    TrailingBytes,
    InvalidTermination,
}

impl std::fmt::Display for HsfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ShortHeader => f.write_str("the stream is shorter than the HSF header"),
            Self::UnsupportedWrapperVersion(version) => {
                write!(f, "wrapper version {version} is not recognized")
            }
            Self::LengthMismatch { declared, actual } => {
                write!(
                    f,
                    "declared payload length {declared} does not match {actual} remaining byte(s)"
                )
            }
            Self::NonZeroWrapperReserved => f.write_str("the wrapper reserved word is nonzero"),
            Self::UnsupportedVersionLine => {
                f.write_str("the HSF version header is not `;; HSF V21.00 \\n`")
            }
            Self::UnexpectedOpcode(name) => write!(f, "expected HSF {name} opcode"),
            Self::UnexpectedField(field) => write!(f, "unexpected HSF {field} value"),
            Self::InvalidBounds => f.write_str("the HSF bounding box is non-finite or inverted"),
            Self::TrailingBytes => {
                f.write_str("unexpected trailing bytes follow the compressed HSF payload")
            }
            Self::InvalidTermination => {
                f.write_str("the inflated HSF stream lacks the expected termination sequence")
            }
        }
    }
}

/// Validates an optional `HSF` stream's wrapper, V21.00 header, bounding box,
/// compressed zlib payload framing, and termination trailer, admitting the
/// header version and scene bounding box (in metres) into source attributes.
/// The compressed HOOPS scene-graph opcodes remain undecoded, so the stream is
/// charged as decoded in part under `ironcad/scene.decode-pending`.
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
    container::partial_stream(ctx, snapshot, HSF, spare, |stream| {
        let (header, compressed) = match parse_header(stream) {
            Ok(parsed) => parsed,
            Err(error) => return Ok(Err(error.to_string())),
        };
        if let Err(reason) = validate_compressed_payload(ctx, compressed)? {
            return Ok(Err(reason));
        }
        let entries = [
            ("hsf_version", header.version.to_owned()),
            ("hsf_bounds_min_m", format_vec3(header.bounds_min_m)),
            ("hsf_bounds_max_m", format_vec3(header.bounds_max_m)),
        ];
        Ok(container::admit_source_attributes(
            ctx,
            attributes,
            &entries,
            "admit IronCAD HSF header metadata",
            "its HSF header metadata",
        ))
    })
}

pub(crate) fn parse_header(stream: View<'_>) -> Result<(HsfHeader, View<'_>), HsfError> {
    let bytes = stream.window();
    if bytes.len() < WRAPPER_LEN {
        return Err(HsfError::ShortHeader);
    }
    let wrapper_version = View::u32_le_at(bytes, 0).ok_or(HsfError::ShortHeader)?;
    let declared_len = View::u32_le_at(bytes, 4).ok_or(HsfError::ShortHeader)?;
    let reserved = View::u32_le_at(bytes, 8).ok_or(HsfError::ShortHeader)?;
    if wrapper_version != WRAPPER_VERSION {
        return Err(HsfError::UnsupportedWrapperVersion(wrapper_version));
    }
    if reserved != 0 {
        return Err(HsfError::NonZeroWrapperReserved);
    }
    let remaining = bytes
        .len()
        .checked_sub(WRAPPER_LEN)
        .ok_or(HsfError::ShortHeader)?;
    if usize::try_from(declared_len).ok() != Some(remaining) {
        return Err(HsfError::LengthMismatch {
            declared: u64::from(declared_len),
            actual: remaining,
        });
    }

    let mut pos = WRAPPER_LEN;
    if take_at(bytes, &mut pos, VERSION_LINE.len()) != Some(VERSION_LINE) {
        return Err(HsfError::UnsupportedVersionLine);
    }

    if bytes.get(pos).copied() != Some(OPCODE_FILE_INFO) {
        return Err(HsfError::UnexpectedOpcode("file-info"));
    }
    pos = pos.checked_add(1).ok_or(HsfError::ShortHeader)?;
    let file_info = View::u32_le_at(bytes, pos).ok_or(HsfError::ShortHeader)?;
    if file_info != FILE_INFO_FLAGS {
        return Err(HsfError::UnexpectedField("file-info flags"));
    }
    pos = pos.checked_add(4).ok_or(HsfError::ShortHeader)?;

    if bytes.get(pos).copied() != Some(OPCODE_BOUNDING_INFO) {
        return Err(HsfError::UnexpectedOpcode("bounding-info"));
    }
    pos = pos.checked_add(1).ok_or(HsfError::ShortHeader)?;
    let bbox_flags = View::u16_le_at(bytes, pos).ok_or(HsfError::ShortHeader)?;
    if bbox_flags != BOUNDING_FLAGS {
        return Err(HsfError::UnexpectedField("bounding-info flags"));
    }
    pos = pos.checked_add(2).ok_or(HsfError::ShortHeader)?;

    let mut bounds = [0_f32; 6];
    for slot in &mut bounds {
        let bits = View::u32_le_at(bytes, pos).ok_or(HsfError::ShortHeader)?;
        let value = f32::from_bits(bits);
        if !value.is_finite() {
            return Err(HsfError::InvalidBounds);
        }
        *slot = if value == 0.0 { 0.0 } else { value };
        pos = pos.checked_add(4).ok_or(HsfError::ShortHeader)?;
    }
    if bounds[0] > bounds[3] || bounds[1] > bounds[4] || bounds[2] > bounds[5] {
        return Err(HsfError::InvalidBounds);
    }

    if bytes.get(pos).copied() != Some(OPCODE_START_COMPRESSION) {
        return Err(HsfError::UnexpectedOpcode("start-compression"));
    }
    pos = pos.checked_add(1).ok_or(HsfError::ShortHeader)?;

    let compressed_start = stream
        .start()
        .checked_add(pos)
        .ok_or(HsfError::ShortHeader)?;
    let compressed = stream
        .child(compressed_start, stream.end())
        .ok_or(HsfError::ShortHeader)?;
    Ok((
        HsfHeader {
            version: VERSION_VALUE,
            bounds_min_m: [bounds[0], bounds[1], bounds[2]],
            bounds_max_m: [bounds[3], bounds[4], bounds[5]],
        },
        compressed,
    ))
}

fn validate_compressed_payload(
    ctx: &DecodeContext<'_>,
    compressed: View<'_>,
) -> Result<Result<(), String>, CodecError> {
    let result =
        ctx.run_part(|| inflate_zlib_member_owned(ctx, compressed, ExpandSpec::Unknown))?;
    let (inflated, consumed) = match result {
        Ok(decoded) => decoded,
        Err(error) => {
            return Ok(Err(format!(
                "the compressed payload does not read ({error})"
            )))
        }
    };
    let tail = compressed.window().get(consumed..).unwrap_or_default();
    if tail != STREAM_TRAILER {
        return Ok(Err(HsfError::TrailingBytes.to_string()));
    }
    if !inflated.ends_with(&TERMINATION_TAIL) {
        return Ok(Err(HsfError::InvalidTermination.to_string()));
    }
    Ok(Ok(()))
}

fn format_vec3(v: [f32; 3]) -> String {
    format!("{},{},{}", v[0], v[1], v[2])
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
    use flate2::write::ZlibEncoder;
    use flate2::Compression;

    use super::{
        parse_header, validate_compressed_payload, HsfError, HsfHeader, FILE_INFO_FLAGS,
        OPCODE_BOUNDING_INFO, OPCODE_FILE_INFO, OPCODE_START_COMPRESSION, STREAM_TRAILER,
        TERMINATION_TAIL, VERSION_LINE, VERSION_VALUE, WRAPPER_VERSION,
    };

    fn make_hsf(bounds: [f32; 6], body: &[u8], trailer: &[u8]) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(body).unwrap();
        let compressed = encoder.finish().unwrap();

        let mut payload = Vec::new();
        payload.extend_from_slice(VERSION_LINE);
        payload.push(OPCODE_FILE_INFO);
        payload.extend_from_slice(&FILE_INFO_FLAGS.to_le_bytes());
        payload.push(OPCODE_BOUNDING_INFO);
        payload.extend_from_slice(&0_u16.to_le_bytes());
        for coord in bounds {
            payload.extend_from_slice(&coord.to_le_bytes());
        }
        payload.push(OPCODE_START_COMPRESSION);
        payload.extend_from_slice(&compressed);
        payload.extend_from_slice(trailer);

        let mut out = Vec::new();
        out.extend_from_slice(&WRAPPER_VERSION.to_le_bytes());
        out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    #[test]
    fn valid_hsf_stream_validates_header_bounds_and_zlib_payload() {
        let mut body = b"scene".to_vec();
        body.extend_from_slice(&TERMINATION_TAIL);
        let bytes = make_hsf([-1.0, -2.0, -0.0, 1.0, 2.0, 3.0], &body, &STREAM_TRAILER);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let (header, compressed) = parse_header(root).unwrap();
        assert_eq!(
            header,
            HsfHeader {
                version: VERSION_VALUE,
                bounds_min_m: [-1.0, -2.0, 0.0],
                bounds_max_m: [1.0, 2.0, 3.0],
            }
        );
        assert!(header.bounds_min_m[2].is_sign_positive());
        assert_eq!(
            validate_compressed_payload(&ctx, compressed).unwrap(),
            Ok(())
        );
    }

    #[test]
    fn malformed_hsf_streams_fail_closed() {
        assert_eq!(
            parse_header(View::over_retained(&[11, 0, 0, 0])).err(),
            Some(HsfError::ShortHeader)
        );

        let mut body = b"ok".to_vec();
        body.extend_from_slice(&TERMINATION_TAIL);
        let good = make_hsf([0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &body, &STREAM_TRAILER);

        let mut bad_ver = good.clone();
        bad_ver[0..4].copy_from_slice(&12_u32.to_le_bytes());
        assert_eq!(
            parse_header(View::over_retained(&bad_ver)).err(),
            Some(HsfError::UnsupportedWrapperVersion(12))
        );

        let mut bad_len = good.clone();
        bad_len.push(0);
        assert_eq!(
            parse_header(View::over_retained(&bad_len)).err(),
            Some(HsfError::LengthMismatch {
                declared: u64::try_from(good.len() - 12).unwrap(),
                actual: good.len() - 11,
            })
        );

        let mut bad_reserved = good.clone();
        bad_reserved[8] = 1;
        assert_eq!(
            parse_header(View::over_retained(&bad_reserved)).err(),
            Some(HsfError::NonZeroWrapperReserved)
        );

        let mut bad_ascii = good.clone();
        bad_ascii[21] = b'2';
        assert_eq!(
            parse_header(View::over_retained(&bad_ascii)).err(),
            Some(HsfError::UnsupportedVersionLine)
        );

        let mut bad_info_op = good.clone();
        bad_info_op[27] = b'X';
        assert_eq!(
            parse_header(View::over_retained(&bad_info_op)).err(),
            Some(HsfError::UnexpectedOpcode("file-info"))
        );

        let mut bad_info_flags = good.clone();
        bad_info_flags[28..32].copy_from_slice(&1_u32.to_le_bytes());
        assert_eq!(
            parse_header(View::over_retained(&bad_info_flags)).err(),
            Some(HsfError::UnexpectedField("file-info flags"))
        );

        let mut inverted = make_hsf([2.0, 0.0, 0.0, 1.0, 1.0, 1.0], &body, &STREAM_TRAILER);
        assert_eq!(
            parse_header(View::over_retained(&inverted)).err(),
            Some(HsfError::InvalidBounds)
        );
        inverted[35..39].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(
            parse_header(View::over_retained(&inverted)).err(),
            Some(HsfError::InvalidBounds)
        );

        let bad_trailer = make_hsf([0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &body, &[0x00, 0x01]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, trailer_root) =
            DecodeContext::from_root_bytes(&bad_trailer, &arena, &policy).unwrap();
        let (_, compressed_trailer) = parse_header(trailer_root).unwrap();
        assert_eq!(
            validate_compressed_payload(&ctx, compressed_trailer).unwrap(),
            Err(HsfError::TrailingBytes.to_string())
        );

        let missing_term = make_hsf([0.0, 0.0, 0.0, 1.0, 1.0, 1.0], b"nope", &STREAM_TRAILER);
        let term_arena = DecodeArena::new();
        let (term_ctx, term_root) =
            DecodeContext::from_root_bytes(&missing_term, &term_arena, &policy).unwrap();
        let (_, compressed_term) = parse_header(term_root).unwrap();
        assert_eq!(
            validate_compressed_payload(&term_ctx, compressed_term).unwrap(),
            Err(HsfError::InvalidTermination.to_string())
        );
    }
}
