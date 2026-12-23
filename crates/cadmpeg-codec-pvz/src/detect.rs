// SPDX-License-Identifier: Apache-2.0
//! Content detection for `.pvz` packages.
//!
//! A ZIP prefix whose first local member is a structure member that declares
//! a known generation, in the binary or the XML form, is [`Confidence::High`]. A ZIP that names a structure member
//! elsewhere is [`Confidence::Medium`], and any other ZIP is
//! [`Confidence::Low`], as for every ZIP-based format.

use cadmpeg_container::{ArchiveSnapshot, LeadingMember};
use cadmpeg_core::bytes::contains;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

use crate::package::{is_structure_name, STRUCTURE_EXTENSION};

/// ZIP local file header signature.
const LOCAL_HEADER_MAGIC: &[u8; 4] = b"PK\x03\x04";
/// ZIP compression method of a stored member.
const METHOD_STORED: u16 = 0;
/// ZIP compression method of a raw-DEFLATE member.
const METHOD_DEFLATE: u16 = 8;
/// Expanded bytes the probe inflates from a leading structure member.
const DETECTION_STRUCTURE_BYTES: usize = 64 * 1024;

/// How strongly a byte prefix names a `.pvz` package.
pub(crate) fn confidence(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Confidence, CodecError> {
    if !prefix.starts_with(LOCAL_HEADER_MAGIC) {
        if ArchiveSnapshot::footer_lists(ctx, prefix, is_structure_name)? {
            return Ok(Confidence::Medium);
        }
        return Ok(Confidence::No);
    }
    if leading_member_is_signed_structure(ctx, prefix)? {
        Ok(Confidence::High)
    } else if contains(prefix, STRUCTURE_EXTENSION.as_bytes()) {
        Ok(Confidence::Medium)
    } else {
        Ok(Confidence::Low)
    }
}

/// Whether the first local member is a structure member whose expanded
/// bytes declare a known generation.
fn leading_member_is_signed_structure(
    ctx: &DecodeContext<'_>,
    prefix: &[u8],
) -> Result<bool, CodecError> {
    let Some(member) = LeadingMember::read(prefix) else {
        return Ok(false);
    };
    if !is_structure_name(member.name) {
        return Ok(false);
    }
    let Some(payload) = member.payload else {
        return Ok(false);
    };
    let declared = match member.method {
        METHOD_STORED => crate::pvs::declared(View::over_retained(payload)),
        METHOD_DEFLATE => {
            let Some(expanded) = ctx.inflate_probe(
                View::over_retained(payload),
                DETECTION_STRUCTURE_BYTES,
                false,
            )?
            else {
                return Ok(false);
            };
            crate::pvs::declared(View::over_retained(&expanded))
        }
        _ => None,
    };
    Ok(declared.is_some())
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::codec::{Codec, Confidence};
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

    use crate::test_support::{deflate_stored_block, package, OL_09, PVS_0304};
    use crate::PvzCodec;

    fn detect(bytes: &[u8]) -> Confidence {
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
        let confidence = PvzCodec.detect(&ctx, root).unwrap();
        ctx.finish_session().unwrap();
        confidence
    }

    #[test]
    fn a_leading_signed_structure_member_is_high() {
        let stored = package(&[("model.pvs", PVS_0304), ("model.ol", OL_09)]);
        assert_eq!(detect(&stored), Confidence::High);

        let deflated = archive(&[
            RawEntry::compressed(
                "model.pvs",
                cadmpeg_test_support::zip_fixture::DEFLATE,
                &deflate_stored_block(PVS_0304),
                PVS_0304,
            ),
            RawEntry::stored("model.ol", OL_09),
        ]);
        assert_eq!(detect(&deflated), Confidence::High);
    }

    #[test]
    fn a_leading_xml_structure_member_with_a_known_version_is_high() {
        let xml: &[u8] = br#"<PV_FILE type="PVS" version="0302"><section_structure/></PV_FILE>"#;
        let bytes = package(&[("model.pvs", xml), ("model.ol", OL_09)]);
        assert_eq!(detect(&bytes), Confidence::High);

        let unknown: &[u8] = br#"<PV_FILE type="PVS" version="0399"></PV_FILE>"#;
        let bytes = package(&[("model.pvs", unknown), ("model.ol", OL_09)]);
        assert_eq!(detect(&bytes), Confidence::Medium);
    }

    #[test]
    fn a_structure_member_after_the_first_member_is_medium() {
        let bytes = package(&[("model.ol", OL_09), ("model.pvs", PVS_0304)]);
        assert_eq!(detect(&bytes), Confidence::Medium);
    }

    #[test]
    fn a_leading_structure_member_without_a_known_signature_is_medium() {
        let bytes = package(&[("model.pvs", b"not a signature"), ("model.ol", OL_09)]);
        assert_eq!(detect(&bytes), Confidence::Medium);
    }

    #[test]
    fn a_zip_without_a_structure_member_is_low() {
        let bytes = package(&[("model.ol", OL_09), ("readme.txt", b"text")]);
        assert_eq!(detect(&bytes), Confidence::Low);
    }

    #[test]
    fn bytes_that_are_not_a_zip_are_no() {
        assert_eq!(detect(PVS_0304), Confidence::No);
        assert_eq!(detect(b""), Confidence::No);
    }
}
