// SPDX-License-Identifier: Apache-2.0
//! Content detection for eDrawings packages and bare HSF model streams.
//!
//! A bare model stream that opens with a valid `;; HSF V<major>.<minor>`
//! comment line is [`Confidence::High`]. A ZIP archive (plain or preceded by
//! the 92-byte eDrawings archive prefix) whose first local member is `eModel`,
//! and whose bytes open with the HSF comment `;; HSF V`, is
//! [`Confidence::High`]. A ZIP that names an `eModel` member any other way is
//! [`Confidence::Medium`]. Any other input is [`Confidence::No`]: a ZIP without
//! an `eModel` member is not an eDrawings package, including a prefixed
//! attachment archive, so the codec stays out of the tie among generic ZIPs.
//! The file extension never takes part.

use cadmpeg_container::{ArchiveSnapshot, LeadingMember};
use cadmpeg_core::bytes::contains;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

use crate::layout::archive_prefix;
use crate::package::{is_model_name, MODEL_MEMBER};
use crate::stream::{self, COMMENT_PREFIX};

/// Length of the optional archive prefix that precedes a ZIP package.
pub(crate) const ARCHIVE_PREFIX_LEN: usize = archive_prefix::LEN;
/// ZIP local file header signature.
const LOCAL_HEADER_MAGIC: &[u8; 4] = b"PK\x03\x04";
/// ZIP compression method of a stored member.
const METHOD_STORED: u16 = 0;
/// ZIP compression method of a raw-DEFLATE member.
const METHOD_DEFLATE: u16 = 8;
/// Compressed bytes of a DEFLATE member that the probe expands. The comment
/// line sits at the front of the expanded bytes, so a short head decides.
const DETECTION_COMPRESSED_BYTES: usize = 1024;
/// Expanded bytes the probe accepts from that head.
const DETECTION_EXPANDED_BYTES: usize = 64 * 1024;

/// Whether `bytes` begins with the fixed header and sentinel of the 92-byte
/// eDrawings archive prefix.
pub(crate) fn has_archive_prefix(bytes: &[u8]) -> bool {
    bytes.len() >= archive_prefix::LEN
        && bytes.starts_with(&archive_prefix::MAGIC_VALUE)
        && bytes
            .get(archive_prefix::LABEL..archive_prefix::LABEL + archive_prefix::LABEL_VALUE.len())
            == Some(&archive_prefix::LABEL_VALUE)
        && View::u32_le_at(bytes, archive_prefix::SENTINEL) == Some(archive_prefix::SENTINEL_VALUE)
}

fn starts_with_prefix_head(bytes: &[u8]) -> bool {
    bytes.starts_with(&archive_prefix::MAGIC_VALUE)
        && bytes
            .get(archive_prefix::LABEL..archive_prefix::LABEL + archive_prefix::LABEL_VALUE.len())
            == Some(&archive_prefix::LABEL_VALUE)
}

/// How strongly a byte prefix names an eDrawings package or bare HSF stream.
pub(crate) fn confidence(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Confidence, CodecError> {
    if stream::has_comment(prefix) {
        return Ok(Confidence::High);
    }
    if starts_with_prefix_head(prefix) {
        if !has_archive_prefix(prefix) {
            return Ok(Confidence::No);
        }
        let archive = prefix.get(ARCHIVE_PREFIX_LEN..).unwrap_or_default();
        return zip_confidence(ctx, archive);
    }
    zip_confidence(ctx, prefix)
}

fn zip_confidence(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Confidence, CodecError> {
    if !prefix.starts_with(LOCAL_HEADER_MAGIC) {
        if ArchiveSnapshot::footer_lists(ctx, prefix, is_model_name)? {
            return Ok(Confidence::Medium);
        }
        return Ok(Confidence::No);
    }
    match leading_member(ctx, prefix)? {
        Leading::SignedModel => Ok(Confidence::High),
        Leading::Model => Ok(Confidence::Medium),
        Leading::Other if contains(prefix, MODEL_MEMBER.as_bytes()) => Ok(Confidence::Medium),
        Leading::Other => Ok(Confidence::No),
    }
}

/// What the first local member of a package is.
enum Leading {
    /// The `eModel` member, and it opens with the HSF comment.
    SignedModel,
    /// The `eModel` member, and its opening bytes are unconfirmed.
    Model,
    /// Another member, or no readable local header.
    Other,
}

fn leading_member(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Leading, CodecError> {
    let Some(member) = LeadingMember::read(prefix) else {
        return Ok(Leading::Other);
    };
    if !is_model_name(member.name) {
        return Ok(Leading::Other);
    }
    let Some(payload) = member.payload else {
        return Ok(Leading::Model);
    };
    let signed = match member.method {
        METHOD_STORED => payload.starts_with(COMMENT_PREFIX),
        METHOD_DEFLATE => {
            let head = payload.get(..DETECTION_COMPRESSED_BYTES).unwrap_or(payload);
            ctx.inflate_probe(View::over_retained(head), DETECTION_EXPANDED_BYTES, false)?
                .is_some_and(|expanded| expanded.starts_with(COMMENT_PREFIX))
        }
        _ => false,
    };
    Ok(if signed {
        Leading::SignedModel
    } else {
        Leading::Model
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::codec::Confidence;
    use cadmpeg_test_support::detection::confidence;
    use cadmpeg_test_support::zip_fixture::stored_archive;

    use crate::test_support::{assembly_package, deflated_part_package, emodel, part_package};
    use crate::EdrawingsCodec;

    #[test]
    fn a_leading_signed_model_member_is_high() {
        assert_eq!(
            confidence(&EdrawingsCodec, &part_package(b"body")),
            Confidence::High
        );
        assert_eq!(
            confidence(&EdrawingsCodec, &assembly_package(b"body")),
            Confidence::High
        );
        assert_eq!(
            confidence(&EdrawingsCodec, &deflated_part_package(b"body")),
            Confidence::High
        );
    }

    #[test]
    fn a_leading_model_member_without_the_comment_is_medium() {
        let bytes = stored_archive(&[("eModel", b"not an HSF stream"), ("scene.xml", b"<a/>")]);
        assert_eq!(confidence(&EdrawingsCodec, &bytes), Confidence::Medium);
    }

    #[test]
    fn a_model_member_after_the_first_member_is_medium() {
        let bytes = stored_archive(&[("scene.xml", b"<a/>"), ("eModel", &emodel(b"body"))]);
        assert_eq!(confidence(&EdrawingsCodec, &bytes), Confidence::Medium);
    }

    #[test]
    fn a_zip_without_a_model_member_is_no() {
        let bytes = stored_archive(&[("model.ol", b"geometry"), ("readme.txt", b"text")]);
        assert_eq!(confidence(&EdrawingsCodec, &bytes), Confidence::No);
    }

    #[test]
    fn a_bare_hsf_stream_is_high_and_invalid_bytes_are_no() {
        assert_eq!(
            confidence(&EdrawingsCodec, &emodel(b"body")),
            Confidence::High
        );
        assert_eq!(
            confidence(&EdrawingsCodec, b";; HSF Vnotaversion\n"),
            Confidence::No
        );
        assert_eq!(confidence(&EdrawingsCodec, b""), Confidence::No);
        assert_eq!(confidence(&EdrawingsCodec, b"PK\x03\x04"), Confidence::No);
    }

    #[test]
    fn a_prefixed_package_is_high_even_when_truncated_past_the_model_header() {
        let prefixed = crate::test_support::prefixed(&part_package(b"body"));
        assert_eq!(confidence(&EdrawingsCodec, &prefixed), Confidence::High);
        assert_eq!(
            confidence(&EdrawingsCodec, &prefixed[..152]),
            Confidence::High
        );
        assert_eq!(confidence(&EdrawingsCodec, &prefixed[..50]), Confidence::No);
        let non_edrawings =
            crate::test_support::prefixed(&stored_archive(&[("model.stp", b"ISO-10303-21;")]));
        assert_eq!(confidence(&EdrawingsCodec, &non_edrawings), Confidence::No);
    }

    #[test]
    fn a_truncated_package_is_still_decided_by_its_leading_member() {
        let bytes = part_package(b"body");
        assert_eq!(confidence(&EdrawingsCodec, &bytes[..60]), Confidence::High);
        assert_eq!(confidence(&EdrawingsCodec, &bytes[..20]), Confidence::No);
    }
}
