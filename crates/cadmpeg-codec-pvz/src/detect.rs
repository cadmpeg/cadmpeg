// SPDX-License-Identifier: Apache-2.0
//! Content detection for `.pvz` packages.
//!
//! A ZIP whose first member is a structure member that declares a known
//! generation, in the binary or the XML form, is [`Confidence::High`]. A ZIP
//! that has a structure member any other way is [`Confidence::Medium`], and any
//! other ZIP is [`Confidence::Low`], as for every ZIP-based format.

use cadmpeg_container::PackageEvidence;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

use crate::package::is_structure_name;

/// How strongly a byte prefix names a `.pvz` package.
pub(crate) fn confidence(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Confidence, CodecError> {
    let evidence = PackageEvidence::read(ctx, prefix, is_structure_name, |head| {
        crate::pvs::declared(View::over_retained(head)).is_some()
    })?;
    Ok(match evidence {
        PackageEvidence::Signed => Confidence::High,
        PackageEvidence::Named | PackageEvidence::Listed => Confidence::Medium,
        PackageEvidence::Zip => Confidence::Low,
        PackageEvidence::None => Confidence::No,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::codec::Confidence;
    use cadmpeg_test_support::detection::confidence;
    use cadmpeg_test_support::zip_fixture::{
        archive, deflate_stored_block, stored_archive, RawEntry,
    };

    use crate::test_support::{OL_09, PVS_0304};
    use crate::PvzCodec;

    #[test]
    fn a_leading_signed_structure_member_is_high() {
        let stored = stored_archive(&[("model.pvs", PVS_0304), ("model.ol", OL_09)]);
        assert_eq!(confidence(&PvzCodec, &stored), Confidence::High);

        let deflated = archive(&[
            RawEntry::compressed(
                "model.pvs",
                cadmpeg_test_support::zip_fixture::DEFLATE,
                &deflate_stored_block(PVS_0304),
                PVS_0304,
            ),
            RawEntry::stored("model.ol", OL_09),
        ]);
        assert_eq!(confidence(&PvzCodec, &deflated), Confidence::High);
    }

    #[test]
    fn a_leading_xml_structure_member_with_a_known_version_is_high() {
        let xml: &[u8] = br#"<PV_FILE type="PVS" version="0302"><section_structure/></PV_FILE>"#;
        let bytes = stored_archive(&[("model.pvs", xml), ("model.ol", OL_09)]);
        assert_eq!(confidence(&PvzCodec, &bytes), Confidence::High);

        let unknown: &[u8] = br#"<PV_FILE type="PVS" version="0399"></PV_FILE>"#;
        let bytes = stored_archive(&[("model.pvs", unknown), ("model.ol", OL_09)]);
        assert_eq!(confidence(&PvzCodec, &bytes), Confidence::Medium);
    }

    #[test]
    fn a_structure_member_after_the_first_member_is_medium() {
        let bytes = stored_archive(&[("model.ol", OL_09), ("model.pvs", PVS_0304)]);
        assert_eq!(confidence(&PvzCodec, &bytes), Confidence::Medium);
    }

    #[test]
    fn a_leading_structure_member_without_a_known_signature_is_medium() {
        let bytes = stored_archive(&[("model.pvs", b"not a signature"), ("model.ol", OL_09)]);
        assert_eq!(confidence(&PvzCodec, &bytes), Confidence::Medium);
    }

    #[test]
    fn a_zip_without_a_structure_member_is_low() {
        let bytes = stored_archive(&[("model.ol", OL_09), ("readme.txt", b"text")]);
        assert_eq!(confidence(&PvzCodec, &bytes), Confidence::Low);
    }

    #[test]
    fn bytes_that_are_not_a_zip_are_no() {
        assert_eq!(confidence(&PvzCodec, PVS_0304), Confidence::No);
        assert_eq!(confidence(&PvzCodec, b""), Confidence::No);
    }
}
