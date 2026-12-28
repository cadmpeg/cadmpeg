// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for standalone Autodesk `ShapeManager` (ASM) and Spatial
//! ACIS B-rep streams (`.sat`, `.smt`, `.smb`, `.sab`) outside any container.
//!
//! Stream content selects the parser: binary `ASM BinaryFile` / `ACIS BinaryFile`
//! headers select the SAB framer, and ASCII header lines select the text
//! parser. Both paths decode through [`cadmpeg_asm::brep`] into neutral model
//! arenas with kernel-side native records under the `sat` namespace.
//!
//! Spatial ACIS save-format majors 217 and 218 are verified; other ACIS majors
//! decode using the nearer verified band's grammar, report
//! `Admission::Unverified`, and charge `source.kernel-dialect-unverified`.
//!
//! <!-- generated: capability sat -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#asmacis-bare-satsmtsmbsab-streams)).
//! <!-- /generated: capability sat -->

mod coverage;
mod decode;
mod detect;
mod dialect;
mod loss;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::FORMAT;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Bare ASM stream codec.
pub struct SatCodec;

impl CodecBackend for SatCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(FORMAT);

    fn detect_impl(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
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
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        let mut decoded = decode::decode(ctx, token, root.window())?;
        if decoded.body.transfer.depth() == cadmpeg_core::decode::DecodeDepth::Container {
            return Ok(decoded);
        }
        decoded.ir.state_root_definition(
            ctx,
            cadmpeg_ir::ids::ProductDefinitionId::compose(
                &cadmpeg_ir::identity_namespace!("sat", "model", "product-definition"),
                cadmpeg_ir::identity_key!("root"),
            ),
            cadmpeg_ir::products::ExternalDocument::default(),
        )?;
        Ok(decoded)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
pub(crate) mod test_support;

#[cfg(test)]
mod integration_tests;
