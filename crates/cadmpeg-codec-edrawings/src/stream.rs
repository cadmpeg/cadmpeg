// SPDX-License-Identifier: Apache-2.0
//! The `eModel` member: the wrapper that precedes the model stream, and the
//! zlib body that follows it.
//!
//! Layout (docs/formats/edrawings.md section 2):
//!
//! 1. a comment line `;; HSF V<major>.<minor> ` ended by `\n`;
//! 2. wrapper records, each opened by one tag byte: `I` (a `u32`), `B` or `b`
//!    (an optional precision byte for stream version 20.90 and later, one
//!    representation flag byte, and six `f32` bounds for flag `0` or four
//!    `f32` values for flag `1`). Every record occurs at most once;
//! 3. one or more body records: the tag `Z`, one zlib stream, and (after the
//!    last block) the tail bytes.
//!
//! The reader consumes records in file order until the `Z` tag. A tag outside
//! those four is malformed; no search for the zlib header takes place. The
//! zlib stream is expanded under the session decompression caps into a new
//! decode space.

use cadmpeg_container::compression::inflate_zlib_member;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

#[cfg(test)]
use crate::layout::wrapper_bounds_precision as bounds_precision;
use crate::layout::{
    wrapper, wrapper_bounds as bounds_record, wrapper_comment as comment, wrapper_info as info,
};

/// Bytes that open the comment line, up to the version number.
pub(crate) const COMMENT_PREFIX: &[u8] = &comment::PREFIX_VALUE;
/// The byte that ends the comment line.
const COMMENT_END: u8 = b'\n';
/// Bytes of one `f32`.
const F32_BYTES: usize = 4;
/// The longest comment line the reader accepts, version number included.
// resource-cap: MAX_COMMENT_LEN = 2
const MAX_COMMENT_LEN: usize = 64;
/// Tag of the info record.
const TAG_INFO: u8 = info::TAG_VALUE;
/// Tag of the bounding-info record.
const TAG_BOUNDS: u8 = bounds_record::TAG_VALUE;
/// Tag of the compact bounding record.
const TAG_BOUNDS_SHORT: u8 = b'b';
/// Tag of the body record.
const TAG_BODY: u8 = wrapper::BODY_TAG_VALUE;
/// The most wrapper records read before the body record.
// resource-cap: MAX_WRAPPER_RECORDS = 2
const MAX_WRAPPER_RECORDS: usize = 8;
/// The most consecutive `Z` blocks inflated for one `eModel` member.
// resource-cap: MAX_COMPRESSED_BLOCKS = 2
const MAX_COMPRESSED_BLOCKS: usize = 128;
/// First stream version whose bounds and selected model records carry a
/// leading precision byte.
pub(crate) const PRECISION_BYTE_VERSION: (u16, u16) = (20, 90);
/// Flag value of a six-float min/max bounding box.
const BOUNDS_BOX_FLAG: u8 = 0;
/// Flag value of a four-float compact bounding representation.
const BOUNDS_COMPACT_FLAG: u8 = 1;
/// Tail the observed files carry after the zlib stream: one zero byte.
const OBSERVED_TAIL: &[u8] = &[0];

/// The stream version the comment line declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamVersion {
    /// Major version number.
    major: u16,
    /// Minor version number.
    minor: u16,
    /// The version number as written, for example `19.10`.
    text: String,
}

impl StreamVersion {
    /// The version number as written.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Returns `(major, minor)`.
    pub(crate) const fn pair(&self) -> (u16, u16) {
        (self.major, self.minor)
    }

    /// Whether the declared version is at least `major.minor`.
    pub(crate) const fn is_at_least(&self, major: u16, minor: u16) -> bool {
        self.major > major || (self.major == major && self.minor >= minor)
    }
}

/// The payload of a `B` or `b` bounding record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BoundsShape {
    /// Flag `0`: minimum and maximum corners in the coordinate unit of the
    /// model stream.
    Box { min: [f32; 3], max: [f32; 3] },
    /// Flag `1`: four `f32` compact bounds.
    Compact([f32; 4]),
}

/// The bounding record (`B` or `b`) of the wrapper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bounds {
    /// Decoded bounding values.
    pub(crate) shape: BoundsShape,
}

/// The records before the body record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wrapper {
    pub(crate) version: StreamVersion,
    /// The `u32` of the `I` record.
    pub(crate) info: Option<u32>,
    pub(crate) bounds: Option<Bounds>,
    /// Offset in the member of the first byte after the `Z` tag.
    pub(crate) body_offset: usize,
}

/// A parsed `eModel` member with its model stream expanded.
pub(crate) struct EModel<'a> {
    /// The inflated model stream.
    pub(crate) body: View<'a>,
    /// Bytes from the first zlib stream byte through the end of the last
    /// zlib stream.
    pub(crate) compressed_len: usize,
    /// Bytes after the last zlib stream.
    pub(crate) tail: &'a [u8],
}

impl EModel<'_> {
    /// Whether the tail is the one zero byte the observed files carry.
    pub(crate) fn tail_is_observed(&self) -> bool {
        self.tail == OBSERVED_TAIL
    }
}

/// Whether `bytes` opens with a valid `;; HSF V<major>.<minor>\n` comment line.
pub(crate) fn has_comment(bytes: &[u8]) -> bool {
    let mut cursor = View::over_retained(bytes);
    read_comment(&mut cursor).is_ok()
}

/// Reads the comment line from the front of `member`.
fn read_comment(member: &mut View<'_>) -> Result<StreamVersion, CodecError> {
    if member.take(COMMENT_PREFIX.len()) != Some(COMMENT_PREFIX) {
        return Err(CodecError::WrongFormat(
            "the eModel member does not open with the HSF comment".into(),
        ));
    }
    let mut line = Vec::new();
    loop {
        let byte = member.req_u8()?;
        if byte == COMMENT_END {
            break;
        }
        line.push(byte);
        if line.len() > MAX_COMMENT_LEN {
            return Err(CodecError::malformed(format_args!(
                "the HSF comment line exceeds {MAX_COMMENT_LEN} bytes"
            )));
        }
    }
    let text = std::str::from_utf8(&line)
        .map_err(|_| CodecError::Malformed("the HSF comment line is not ASCII".into()))?
        .trim_end_matches(' ');
    let parse_part = |part: &str| {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u16>().ok())
            .flatten()
    };
    match text.split_once('.') {
        Some((major_text, minor_text)) => match (parse_part(major_text), parse_part(minor_text)) {
            (Some(major), Some(minor)) => Ok(StreamVersion {
                major,
                minor,
                text: text.to_owned(),
            }),
            _ => Err(CodecError::malformed(format_args!(
                "the HSF comment line names no version number: {text:?}"
            ))),
        },
        None => Err(CodecError::malformed(format_args!(
            "the HSF comment line names no version number: {text:?}"
        ))),
    }
}

fn read_bounds(
    cursor: &mut View<'_>,
    version: &StreamVersion,
    tag_name: &str,
) -> Result<Bounds, CodecError> {
    if version.is_at_least(PRECISION_BYTE_VERSION.0, PRECISION_BYTE_VERSION.1) {
        let value = cursor.req_u8().map_err(|_| truncated(tag_name))?;
        if value != 0 {
            return Err(CodecError::malformed(format_args!(
                "eModel wrapper record {tag_name} uses unsupported precision byte {value}"
            )));
        }
    }
    let flag = cursor.req_u8().map_err(|_| truncated(tag_name))?;
    let floats = |count: usize, cursor: &mut View<'_>| -> Result<Vec<f32>, CodecError> {
        let bytes = cursor
            .req_take(count * F32_BYTES)
            .map_err(|_| truncated(tag_name))?;
        let mut values = Vec::with_capacity(count);
        for index in 0..count {
            values.push(
                View::f32_le_at(bytes, index * F32_BYTES).ok_or_else(|| truncated(tag_name))?,
            );
        }
        Ok(values)
    };
    let shape = match flag {
        BOUNDS_BOX_FLAG => {
            let values = floats(6, cursor)?;
            BoundsShape::Box {
                min: [values[0], values[1], values[2]],
                max: [values[3], values[4], values[5]],
            }
        }
        BOUNDS_COMPACT_FLAG => {
            let values = floats(4, cursor)?;
            BoundsShape::Compact([values[0], values[1], values[2], values[3]])
        }
        other => {
            return Err(CodecError::malformed(format_args!(
                "eModel wrapper record {tag_name} has undefined representation flag {other}"
            )));
        }
    };
    Ok(Bounds { shape })
}

/// Reads the wrapper records up to and including the `Z` tag. Does not touch
/// the zlib stream.
pub(crate) fn read_wrapper(member: View<'_>) -> Result<Wrapper, CodecError> {
    let mut cursor = member;
    let version = read_comment(&mut cursor)?;
    let mut info = None;
    let mut bounds = None;
    let mut long_bounds = false;
    let mut short_bounds = false;
    for _ in 0..MAX_WRAPPER_RECORDS {
        let tag_offset = cursor.position();
        let mut record = cursor;
        match cursor.req_u8()? {
            TAG_INFO => {
                let bytes = record.req_take(info::LEN)?;
                cursor.req_take(info::LEN - 1)?;
                let value = View::u32_le_at(bytes, info::VALUE).ok_or_else(|| truncated("I"))?;
                if info.replace(value).is_some() {
                    return Err(repeated("I", tag_offset));
                }
            }
            tag @ (TAG_BOUNDS | TAG_BOUNDS_SHORT) => {
                let name = if tag == TAG_BOUNDS { "B" } else { "b" };
                let parsed = read_bounds(&mut cursor, &version, name)?;
                if tag == TAG_BOUNDS {
                    if long_bounds {
                        return Err(repeated("B", tag_offset));
                    }
                    long_bounds = true;
                    bounds = Some(parsed);
                } else if short_bounds {
                    return Err(repeated("b", tag_offset));
                } else {
                    short_bounds = true;
                    if !long_bounds {
                        bounds = Some(parsed);
                    }
                }
            }
            TAG_BODY => {
                return Ok(Wrapper {
                    version,
                    info,
                    bounds,
                    body_offset: cursor.position(),
                });
            }
            other => {
                return Err(CodecError::malformed(format_args!(
                    "eModel wrapper record at offset {tag_offset} has the undefined tag {other:#04x}"
                )));
            }
        }
    }
    Err(CodecError::malformed(format_args!(
        "eModel wrapper holds no body record within {MAX_WRAPPER_RECORDS} records"
    )))
}

fn truncated(tag: &str) -> CodecError {
    CodecError::malformed(format_args!("eModel wrapper record {tag} is truncated"))
}

fn repeated(tag: &str, offset: usize) -> CodecError {
    CodecError::malformed(format_args!(
        "eModel wrapper record {tag} at offset {offset} occurs twice"
    ))
}

fn byte_at(view: View<'_>, offset: usize) -> Option<u8> {
    let rel = offset.checked_sub(view.start())?;
    view.window().get(rel).copied()
}

/// Expands one or more consecutive `Z` zlib blocks of an `eModel` member
/// starting from an already parsed wrapper.
pub(crate) fn parse_with_wrapper<'a>(
    ctx: &DecodeContext<'a>,
    member: View<'a>,
    wrapper: &Wrapper,
) -> Result<EModel<'a>, CodecError> {
    let rest = member
        .child(wrapper.body_offset, member.end())
        .ok_or_else(|| CodecError::Malformed("eModel body lies outside the member".into()))?;
    let (first_body, first_len) = inflate_zlib_member(ctx, rest, ExpandSpec::Unknown)?;
    let mut cursor = wrapper
        .body_offset
        .checked_add(first_len)
        .ok_or_else(|| CodecError::Malformed("eModel body length overflows".into()))?;
    let mut combined = None;
    for _ in 1..MAX_COMPRESSED_BLOCKS {
        if byte_at(member, cursor) != Some(TAG_BODY) {
            break;
        }
        let exp = match combined.as_mut() {
            Some(exp) => exp,
            None => {
                let mut exp = ctx.begin_expand(ExpandSpec::Unknown)?;
                exp.write(first_body.window())?;
                combined.insert(exp)
            }
        };
        let block_start = cursor
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("eModel body offset overflows".into()))?;
        let block_view = member
            .child(block_start, member.end())
            .ok_or_else(|| CodecError::Malformed("eModel body lies outside the member".into()))?;
        let (block_body, block_len) = inflate_zlib_member(ctx, block_view, ExpandSpec::Unknown)?;
        exp.write(block_body.window())?;
        cursor = block_start
            .checked_add(block_len)
            .ok_or_else(|| CodecError::Malformed("eModel body length overflows".into()))?;
    }
    if byte_at(member, cursor) == Some(TAG_BODY) {
        return Err(CodecError::malformed(format_args!(
            "eModel exceeds {MAX_COMPRESSED_BLOCKS} consecutive compressed blocks"
        )));
    }
    let tail = member
        .child(cursor, member.end())
        .map(View::window)
        .ok_or_else(|| CodecError::Malformed("eModel tail lies outside the member".into()))?;
    let body = match combined {
        Some(exp) => exp.finalize()?,
        None => first_body,
    };
    Ok(EModel {
        body,
        compressed_len: cursor - wrapper.body_offset,
        tail,
    })
}

/// Checks layout constants for `wrapper_bounds_precision` against `read_bounds`.
#[cfg(test)]
fn check_precision_layout() {
    assert_eq!(bounds_precision::TAG_VALUE, TAG_BOUNDS);
    assert_eq!(bounds_precision::PRECISION, 1);
    assert_eq!(bounds_precision::FLAG, 2);
    assert_eq!(bounds_precision::MIN, 3);
    assert_eq!(bounds_precision::MAX, 15);
    assert_eq!(bounds_precision::LEN, 27);
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
    use cadmpeg_core::CodecError;

    use super::{parse_with_wrapper, read_wrapper, BoundsShape};
    use crate::test_support::{emodel, emodel_with, zlib_stored, DEFAULT_BOUNDS};

    /// Parses `member` as the root of a fresh session.
    fn parsed(member: &[u8], policy: &DecodePolicy) -> Result<(Vec<u8>, Vec<u8>), CodecError> {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(member, &arena, policy).unwrap();
        let wrapper = read_wrapper(root)?;
        let model = parse_with_wrapper(&ctx, root, &wrapper)?;
        Ok((model.body.window().to_vec(), model.tail.to_vec()))
    }

    #[test]
    fn the_observed_layout_parses() {
        let member = emodel(b"stream body");
        let wrapper = read_wrapper(View::over_retained(&member)).unwrap();
        assert_eq!(wrapper.version.text(), "19.10");
        assert_eq!(wrapper.info, Some(4));
        let bounds = wrapper.bounds.unwrap();
        assert_eq!(
            bounds.shape,
            BoundsShape::Box {
                min: [DEFAULT_BOUNDS[0], DEFAULT_BOUNDS[1], DEFAULT_BOUNDS[2]],
                max: [DEFAULT_BOUNDS[3], DEFAULT_BOUNDS[4], DEFAULT_BOUNDS[5]],
            }
        );
        let (body, tail) = parsed(&member, &DecodePolicy::default()).unwrap();
        assert_eq!(body, b"stream body");
        assert_eq!(tail, [0]);
    }

    #[test]
    fn version_20_90_wrapper_reads_info_value_and_precision_byte() {
        let mut records = vec![b'I'];
        records.extend_from_slice(&0x8004_u32.to_le_bytes());
        records.extend_from_slice(&[b'B', 0, 0]);
        for value in DEFAULT_BOUNDS {
            records.extend_from_slice(&value.to_le_bytes());
        }
        let member = emodel_with("20.90", &records, &zlib_stored(b"body"), &[0]);
        let wrapper = read_wrapper(View::over_retained(&member)).unwrap();
        assert_eq!(wrapper.version.text(), "20.90");
        assert_eq!(wrapper.info, Some(0x8004));
        let bounds = wrapper.bounds.unwrap();
        assert_eq!(
            bounds.shape,
            BoundsShape::Box {
                min: [DEFAULT_BOUNDS[0], DEFAULT_BOUNDS[1], DEFAULT_BOUNDS[2]],
                max: [DEFAULT_BOUNDS[3], DEFAULT_BOUNDS[4], DEFAULT_BOUNDS[5]],
            }
        );
        assert_eq!(wrapper.body_offset, 48);
        let (body, tail) = parsed(&member, &DecodePolicy::default()).unwrap();
        assert_eq!(body, b"body");
        assert_eq!(tail, [0]);
        super::check_precision_layout();

        records[6] = 1;
        let bad = emodel_with("20.90", &records, &zlib_stored(b"body"), &[0]);
        assert!(matches!(
            read_wrapper(View::over_retained(&bad)),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn compact_bounds_and_lowercase_bounds_record_parse() {
        let mut records = vec![b'b', 1];
        for value in [1.0_f32, 2.0, 3.0, 4.0] {
            records.extend_from_slice(&value.to_le_bytes());
        }
        let member = emodel_with("19.10", &records, &zlib_stored(b"x"), &[0]);
        let wrapper = read_wrapper(View::over_retained(&member)).unwrap();
        assert_eq!(
            wrapper.bounds.unwrap().shape,
            BoundsShape::Compact([1.0, 2.0, 3.0, 4.0])
        );
    }

    #[test]
    fn lowercase_bounds_followed_by_uppercase_bounds_parses_and_prefers_uppercase() {
        let mut records = vec![b'b', 1];
        for value in [1.0_f32, 2.0, 3.0, 4.0] {
            records.extend_from_slice(&value.to_le_bytes());
        }
        records.extend_from_slice(&[b'B', 0]);
        for value in DEFAULT_BOUNDS {
            records.extend_from_slice(&value.to_le_bytes());
        }
        let member = emodel_with("19.10", &records, &zlib_stored(b"x"), &[0]);
        let wrapper = read_wrapper(View::over_retained(&member)).unwrap();
        assert_eq!(
            wrapper.bounds.unwrap().shape,
            BoundsShape::Box {
                min: [DEFAULT_BOUNDS[0], DEFAULT_BOUNDS[1], DEFAULT_BOUNDS[2]],
                max: [DEFAULT_BOUNDS[3], DEFAULT_BOUNDS[4], DEFAULT_BOUNDS[5]],
            }
        );
    }

    #[test]
    fn consecutive_compressed_blocks_concatenate() {
        let mut payload = zlib_stored(b"first-");
        payload.push(b'Z');
        payload.extend_from_slice(&zlib_stored(b"second"));
        let member = emodel_with("19.10", &[], &payload, &[0]);
        let (body, tail) = parsed(&member, &DecodePolicy::default()).unwrap();
        assert_eq!(body, b"first-second");
        assert_eq!(tail, [0]);
    }

    #[test]
    fn stored_zip_and_prefixed_zip_concatenate_multiple_z_blocks() {
        use crate::package::Package;
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let mut prefix = Vec::with_capacity(92);
        prefix.extend_from_slice(b"[\x01\0\0\0\xbe\r2008+ archive");
        prefix.resize(88, 0);
        prefix.extend_from_slice(&0x7fff_ffff_u32.to_le_bytes());

        for (blocks, expected) in [
            (
                vec![b"part-one-".as_slice(), b"part-two"],
                b"part-one-part-two".as_slice(),
            ),
            (
                vec![b"alpha-".as_slice(), b"beta-", b"gamma"],
                b"alpha-beta-gamma".as_slice(),
            ),
        ] {
            let mut payload = zlib_stored(blocks[0]);
            for block in &blocks[1..] {
                payload.push(b'Z');
                payload.extend_from_slice(&zlib_stored(block));
            }
            let member_bytes = emodel_with("19.10", &[], &payload, &[0]);
            let zip = archive(&[RawEntry::stored("eModel", &member_bytes)]);
            let mut prefixed = prefix.clone();
            prefixed.extend_from_slice(&zip);

            for (label, bytes) in [("plain", zip), ("prefixed", prefixed)] {
                let arena = DecodeArena::new();
                let policy = DecodePolicy::default();
                let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
                let package = Package::open(&ctx, root).unwrap();
                let member = package.model(&ctx).unwrap();
                let wrapper = read_wrapper(member).unwrap();
                let model = parse_with_wrapper(&ctx, member, &wrapper).unwrap();
                assert_eq!(
                    model.body.window(),
                    expected,
                    "{label} with {} Z blocks",
                    blocks.len()
                );
                assert_eq!(model.tail, [0]);
            }

            // Also pass a child view with non-zero start() directly.
            let mut padded = vec![0xaa_u8; 16];
            padded.extend_from_slice(&member_bytes);
            padded.extend_from_slice(&[0xbb_u8; 8]);
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, root) = DecodeContext::from_root_bytes(&padded, &arena, &policy).unwrap();
            let sub = root.child(16, 16 + member_bytes.len()).unwrap();
            assert_eq!(sub.start(), 16);
            let wrapper = read_wrapper(sub).unwrap();
            let model = parse_with_wrapper(&ctx, sub, &wrapper).unwrap();
            assert_eq!(
                model.body.window(),
                expected,
                "child view with {} Z blocks",
                blocks.len()
            );
            assert_eq!(model.tail, [0]);
        }
    }

    /// The layout table of section 2.1: 15, 5, and 26 bytes, then the `Z` tag
    /// and the zlib stream at offset 47.
    #[test]
    fn the_wrapper_offsets_follow_the_layout_table() {
        use crate::layout::{wrapper, wrapper_bounds, wrapper_comment, wrapper_info};
        assert_eq!(wrapper::COMMENT, 0);
        assert_eq!(wrapper::INFO, wrapper_comment::LEN);
        assert_eq!(wrapper::BOUNDS, wrapper::INFO + wrapper_info::LEN);
        assert_eq!(wrapper::BODY_TAG, wrapper::BOUNDS + wrapper_bounds::LEN);
        assert_eq!(wrapper::LEN, wrapper::BODY_TAG + 1);
        let member = emodel(b"x");
        assert_eq!(
            member.get(wrapper::BODY_TAG),
            Some(&wrapper::BODY_TAG_VALUE)
        );
        let parsed = read_wrapper(View::over_retained(&member)).unwrap();
        assert_eq!(parsed.body_offset, wrapper::LEN);
    }

    #[test]
    fn a_wrapper_without_optional_records_parses() {
        let member = emodel_with("19.10", &[], &zlib_stored(b"x"), &[]);
        let wrapper = read_wrapper(View::over_retained(&member)).unwrap();
        assert_eq!((wrapper.info, wrapper.bounds), (None, None));
        let (body, tail) = parsed(&member, &DecodePolicy::default()).unwrap();
        assert_eq!(body, b"x");
        assert!(tail.is_empty());
    }

    #[test]
    fn a_damaged_wrapper_is_an_error() {
        let good = emodel(b"x");
        let mut no_comment = good.clone();
        no_comment[0] = b'#';
        let mut bad_version = good.clone();
        bad_version[8] = b'x';
        let mut bad_tag = good.clone();
        bad_tag[15] = b'Q';
        let truncated_info = good[..17].to_vec();
        let truncated_bounds = good[..30].to_vec();
        let long_comment = [b";; HSF V".as_slice(), &[b'1'; 80]].concat();
        let repeated_info = emodel_with("19.10", &[b'I', 4, 0, 0, 0, b'I', 4, 0, 0, 0], &[], &[]);
        for (member, expected_wrong_format) in [
            (no_comment, true),
            (bad_version, false),
            (bad_tag, false),
            (truncated_info, false),
            (truncated_bounds, false),
            (long_comment, false),
            (repeated_info, false),
            (Vec::new(), true),
        ] {
            let error = read_wrapper(View::over_retained(&member)).unwrap_err();
            assert_eq!(
                matches!(error, CodecError::WrongFormat(_)),
                expected_wrong_format,
                "{error}"
            );
        }
    }

    #[test]
    fn a_wrapper_that_never_reaches_the_body_record_is_malformed() {
        let info = [b'I', 4, 0, 0, 0].repeat(9);
        let member = [b";; HSF V19.10 \n".as_slice(), &info].concat();
        assert!(matches!(
            read_wrapper(View::over_retained(&member)),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn a_truncated_or_damaged_zlib_stream_is_an_error() {
        let member = emodel(&[7_u8; 300]);
        let cut = member[..member.len() - 6].to_vec();
        let mut damaged = member.clone();
        let header = damaged.len() - zlib_stored(&[7_u8; 300]).len() - 1;
        damaged[header] = 0xff;
        for bad in [cut, damaged] {
            let error = parsed(&bad, &DecodePolicy::default()).unwrap_err();
            assert!(matches!(error, CodecError::Malformed(_)), "{error}");
        }
    }

    #[test]
    fn an_expansion_past_the_cap_is_a_resource_refusal() {
        let member = emodel(&[1_u8; 4096]);
        let mut policy = DecodePolicy::default();
        policy.limits.max_decompressed_bytes_per_expand = 64;
        let error = parsed(&member, &policy).unwrap_err();
        assert!(matches!(error, CodecError::ResourceLimit(_)), "{error}");
    }
}
