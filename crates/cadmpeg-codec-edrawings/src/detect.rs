// SPDX-License-Identifier: Apache-2.0
//! Content detection for eDrawings packages.
//!
//! A ZIP whose first member is `eModel`, and whose bytes open with the HSF
//! comment `;; HSF V`, is [`Confidence::High`]. A ZIP that has an `eModel`
//! member any other way is [`Confidence::Medium`]. Any other input is
//! [`Confidence::No`]: a ZIP without an `eModel` member is not an eDrawings
//! package, so the codec stays out of the tie among generic ZIPs. The file
//! extension never takes part.

use cadmpeg_container::PackageEvidence;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

use crate::package::is_model_name;
use crate::stream::COMMENT_PREFIX;

/// How strongly a byte prefix names an eDrawings package.
pub(crate) fn confidence(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Confidence, CodecError> {
    let evidence = PackageEvidence::read(ctx, prefix, is_model_name, |head| {
        head.starts_with(COMMENT_PREFIX)
    })?;
    Ok(match evidence {
        PackageEvidence::Signed => Confidence::High,
        PackageEvidence::Named | PackageEvidence::Listed => Confidence::Medium,
        PackageEvidence::Zip | PackageEvidence::None => Confidence::No,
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
    fn bytes_that_are_not_a_zip_are_no() {
        assert_eq!(
            confidence(&EdrawingsCodec, &emodel(b"body")),
            Confidence::No
        );
        assert_eq!(confidence(&EdrawingsCodec, b""), Confidence::No);
        assert_eq!(confidence(&EdrawingsCodec, b"PK\x03\x04"), Confidence::No);
    }

    #[test]
    fn a_truncated_package_is_still_decided_by_its_leading_member() {
        let bytes = part_package(b"body");
        assert_eq!(confidence(&EdrawingsCodec, &bytes[..60]), Confidence::High);
        assert_eq!(confidence(&EdrawingsCodec, &bytes[..20]), Confidence::No);
    }
}
