// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for PTC Creo View (`ProductView`) `.pvz` packages.
//!
//! A `.pvz` package is a ZIP archive with one `.pvs` structure member (binary
//! or XML) and `.ol` geometry members. [`PvzCodec`] implements
//! [`cadmpeg_ir::codec::Codec`], classifying dialect from the `.pvs`
//! generation, building product definitions and the expanded occurrence tree,
//! and decoding referenced `.ol` members into neutral B-rep bodies,
//! tessellations, and appearances in millimetres.
//!
//! <!-- generated: capability pvz -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#creo-view-pvz)).
//! <!-- /generated: capability pvz -->
//!
//! # Inspect
//!
//! ```no_run
//! use std::fs::File;
//!
//! use cadmpeg_codec_pvz::PvzCodec;
//! use cadmpeg_core::decode::InspectOptions;
//! use cadmpeg_ir::codec::Codec;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut input = File::open("assembly.pvz")?;
//! let summary = PvzCodec.inspect(&mut input, &InspectOptions::default())?;
//! for entry in &summary.entries {
//!     println!("{} {}", entry.role, entry.name);
//! }
//! # Ok(())
//! # }
//! ```

mod brep;
mod decode;
mod detect;
mod dialect;
mod gzip;
mod ids;
mod inspect;
/// Byte-offset constants generated from `docs/layouts/creo_view_pvz.toml`.
mod layout;
mod loss;
mod model;
mod ol;
mod package;
mod pvs;
mod read;
mod tlv;
mod tolerance;

#[doc(hidden)]
pub mod fuzz;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ContainerSummary;

/// Codec for PTC Creo View `.pvz` packages.
#[derive(Debug, Default, Clone, Copy)]
pub struct PvzCodec;

impl CodecBackend for PvzCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        detect::confidence(ctx, prefix.window())
    }

    fn is_package(members: &[&str]) -> bool {
        members.iter().any(|name| package::is_structure_name(name))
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
            crate::ids::document(),
            cadmpeg_ir::products::ExternalDocument::default(),
        )?;
        Ok(decoded)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
pub(crate) mod test_support;
