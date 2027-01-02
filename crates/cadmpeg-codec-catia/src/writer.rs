// SPDX-License-Identifier: Apache-2.0
//! Retained `CATPart` replay and in-place dimension edits.

mod patch;
#[cfg(test)]
mod patch_tests;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    kept_source::KeptSource,
    target::{ResolvedWrite, SourceOnly},
    ArenaCoverage, EditSupport, EncodeInput, EncoderBackend, ExportBody, NativeDispositions,
    WritePath,
};
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::export::{CensusBasis, EntityCensus};

use crate::variant::Variant;
use crate::{CatiaCodec, V5DocumentKind};

const fn row(variant: Variant) -> TargetDescriptor {
    TargetDescriptor {
        id: variant.id(),
        aliases: &[],
    }
}

const PART_ROWS: &[TargetDescriptor] = &[
    row(Variant::StandardNested),
    row(Variant::FbbOnly),
    row(Variant::ZeroEntity),
    row(Variant::FloatPackedInnerNoFbb),
    row(Variant::E5Stream),
    row(Variant::InnerNoDirectory),
    row(Variant::NoGeometryStore),
    row(Variant::Unknown),
];

impl EncoderBackend for CatiaCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "CATIA";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = true;
    const EDIT_SUPPORT: EditSupport = EditSupport::VerifiedHistory;
    type Target = SourceOnly;
    const TARGET: SourceOnly = SourceOnly(cadmpeg_ir::write_catalog!(PART_ROWS, None));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        let (image, edited) =
            match input.kept_source(ctx, crate::ids::source_image_id().as_str())? {
                KeptSource::Unavailable => {
                    return Err(target.unavailable("a retained CATPart is required"))
                }
                KeptSource::Edited(image) => (image, true),
                KeptSource::Unedited(image) => (image, false),
            };
        let root = ctx.open_input(image, "read retained CATPart")?;
        if input
            .fidelity()
            .is_none_or(|f| f.decode_digest != Sha256Digest::digest(image))
            || crate::classify_v5_document(image) != V5DocumentKind::CatPart
        {
            return Err(target.unavailable("the retained image is not the original CATPart"));
        }
        let (bytes, path) = if edited {
            let bytes = patch::apply(ctx, token, input.ir(), root)?.ok_or_else(|| {
                target.unavailable("only supported literal CATPart dimensions can be patched")
            })?;
            (
                bytes,
                WritePath::Patched {
                    consumption: cadmpeg_ir::codec::write::PatchConsumption::Replayed,
                },
            )
        } else {
            (image.to_vec(), WritePath::VerbatimReplay)
        };
        let mut body = ExportBody::new(
            bytes,
            EntityCensus {
                counts: input.ir().census(),
                ..EntityCensus::new(CensusBasis::IrArenas)
            },
            path,
            ArenaCoverage::Complete,
            NativeDispositions::written(),
        );
        if edited {
            // The patch touches only decoded literals and update flags.
            body.retain_unread_feature_operands();
            body.notes
                .push("Update the part in CATIA to rebuild the modified dimensions.".to_owned());
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

    use crate::test_support::test_container::{outer_package_catpart, standard_catpart};
    use crate::CatiaCodec;

    pub(super) fn decode(bytes: &[u8]) -> DecodeResult {
        CatiaCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode")
    }

    pub(super) fn refused(input: EncodeInput<'_>) {
        assert!(matches!(
            CatiaCodec.plan(input),
            Err(cadmpeg_ir::codec::write::EncodeError::UnsupportedTarget(_))
        ));
    }

    #[test]
    fn replay_preserves_bytes_and_only_accepts_the_source_dialect() {
        let part = standard_catpart();
        let decoded = decode(&part);
        let input = EncodeInput::of_decode(&decoded);
        assert!(CatiaCodec.targets().is_empty());
        CatiaCodec
            .plan(input.with_target(TargetRequest::Explicit("standard-nested")))
            .expect("same dialect");
        refused(EncodeInput::of_decode(&decoded).with_target(TargetRequest::Explicit("fbb-only")));
    }

    #[test]
    fn replay_refuses_edits_missing_fidelity_and_mismatched_image_digest() {
        let decoded = decode(&standard_catpart());
        refused(EncodeInput::new(decoded.ir(), None));
        let mut edited = decoded.ir().clone();
        edited.geometry = cadmpeg_ir::brep::Topology::default();
        assert_ne!(edited.geometry, decoded.ir().geometry);
        refused(EncodeInput::new(&edited, Some(decoded.source_fidelity())));
        let mut fidelity = decoded.source_fidelity().clone();
        fidelity.decode_digest = cadmpeg_ir::hash::digest::Sha256Digest::digest(b"other");
        refused(EncodeInput::new(decoded.ir(), Some(&fidelity)));
    }

    #[test]
    fn replay_checks_the_input_limit_and_requires_a_native_source() {
        let bytes = standard_catpart();
        let decoded = decode(&bytes);
        let mut limits = cadmpeg_core::decode::ResourceLimits::desktop();
        limits.max_input_bytes = u64::try_from(bytes.len()).expect("length") - 1;
        assert!(matches!(
            CatiaCodec.plan(EncodeInput::of_decode(&decoded).with_limits(limits)),
            Err(cadmpeg_ir::codec::write::EncodeError::ResourceLimit(_))
        ));
        refused(EncodeInput::new(&cadmpeg_ir::CadIr::empty(), None));
    }

    #[test]
    fn a_product_cannot_be_replayed_as_a_part() {
        let bytes = outer_package_catpart(&[("Data", b"CATProdCont\0ASMPRODUCT\0instance-tree")]);
        assert_eq!(
            crate::classify_v5_document(&bytes),
            crate::V5DocumentKind::CatProduct
        );
        let decoded = decode(&bytes);
        refused(EncodeInput::of_decode(&decoded));
    }
}
