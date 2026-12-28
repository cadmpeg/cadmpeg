// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `SolidWorks` `eDrawings` part (`.eprt`), assembly
//! (`.easm`), and drawing (`.edrw`) packages and bare HSF model streams.
//!
//! An `eDrawings` package is a ZIP archive (plain or preceded by a 92-byte
//! archive prefix) whose `eModel` member contains a HOOPS Stream Format (HSF)
//! stream: a header comment line, wrapper records, and zlib-compressed body
//! blocks. [`EdrawingsCodec`] implements [`cadmpeg_ir::codec::Codec`],
//! detecting packages by `eModel` and bare streams by the HSF header comment,
//! and classifying the dialect from the stream version in the header comment.
//!
//! Because HSF streams carry display meshes only, each body decodes into a
//! faceted B-rep with planar faces and straight edges, reporting
//! `edrawings/geometry.reconstructed-from-mesh`. Parts produce one part
//! definition; assemblies produce shared part definitions, group definitions,
//! and an occurrence tree with absolute placements in millimetres.
//!
//! <!-- generated: capability edrawings -->
//! Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidworks-edrawings-eprt-easm-and-edrw)).
//! <!-- /generated: capability edrawings -->
//!
//! # Inspect
//!
//! ```no_run
//! use std::fs::File;
//!
//! use cadmpeg_codec_edrawings::EdrawingsCodec;
//! use cadmpeg_core::decode::InspectOptions;
//! use cadmpeg_ir::codec::Codec;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut input = File::open("part.eprt")?;
//! let summary = EdrawingsCodec.inspect(&mut input, &InspectOptions::default())?;
//! for entry in &summary.entries {
//!     println!("{} {}", entry.role, entry.name);
//! }
//! # Ok(())
//! # }
//! ```

mod decode;
mod detect;
mod dialect;
mod header;
mod hsf;
mod ids;
mod inspect;
/// Byte-offset constants generated from `docs/layouts/edrawings.toml`.
mod layout;
mod loss;
mod mesh_brep;
mod package;
mod stream;

#[doc(hidden)]
pub mod fuzz;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ContainerSummary;

/// Codec for eDrawings `.eprt`, `.easm`, and `.edrw` packages and bare HSF streams.
#[derive(Debug, Default, Clone, Copy)]
pub struct EdrawingsCodec;

impl CodecBackend for EdrawingsCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        detect::confidence(ctx, prefix.window())
    }

    fn is_package(members: &[&str]) -> bool {
        members.iter().any(|name| package::is_model_name(name))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        inspect::inspect(ctx, root)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        let mut decoded = decode::decode(ctx, root)?;
        decoded.ir.state_root_definition(
            ctx,
            crate::ids::definition(0),
            cadmpeg_ir::products::ExternalDocument::default(),
        )?;
        Ok(decoded)
    }
}

#[cfg(test)]
mod geometry_tests;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
pub(crate) mod test_support;
