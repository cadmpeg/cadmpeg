// SPDX-License-Identifier: Apache-2.0
//! Decode and write standalone Parasolid transmit files.
//!
//! A transmit file opens with a text preamble of two banner lines and
//! `**PART<n>;` sections, and the transmit stream follows the end-of-header
//! line. The preamble `FORMAT` key names the stream form. A neutral-binary
//! stream (`.x_b`, `.xmt_bin`) decodes through the shared Parasolid driver into
//! boundary topology and carriers. A text stream (`.x_t`, `.xmt_txt`) reads
//! into the neutral-binary stream that its tokens state and decodes through the
//! same driver.
//!
//! The writer synthesizes `xt:transmit-binary` files from neutral IR: the
//! preamble with `FORMAT=binary`, then one neutral-binary stream that holds
//! every body in one partition through the shared Parasolid transmit writer,
//! and ASSEMBLY, INSTANCE, and TRANSFORM records for the occurrence tree.
//!
//! <!-- generated: capability xt -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#parasolid-transmit-files)).
//! <!-- /generated: capability xt -->

mod decode;
mod detect;
mod dialect;
mod encode;
mod loss;
mod open;

use self::dialect::registry_ids::FORMAT;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, View};
use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ContainerSummary;

/// Standalone Parasolid transmit-file codec.
pub struct XtCodec;

impl XtCodec {
    /// Parasolid dialect grammars this host verifies under their own identities.
    pub const VERIFIED_PARASOLID_GRAMMARS: &'static [DialectId] = &[];
}

impl CodecBackend for XtCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(detect::confidence(prefix.window()))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        detect::inspect(ctx, root)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, root)
    }
}

impl EncoderBackend for XtCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "XT";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Geometry);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    const APPLIES_DEACTIVATION: bool = true;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(encode::TARGETS, Some(0));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        input: EncodeInput<'_>,
        _target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        encode::encode(ctx, input)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
pub(crate) mod test_support;
