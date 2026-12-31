// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Autodesk `DWF` and `DWFx` packages and legacy `DWF`
//! streams (`.dwf`, `.dwfx`) into [`cadmpeg_ir::CadIr`].
//!
//! [`DwfCodec`] detects legacy `(DWF V00.xx)` streams, `DWF` v6 ZIP packages
//! (with or without the 12-byte `(DWF V06.xx)` header prefix), and `DWFx`
//! ECMA-376 OPC/XPS ZIP packages; classifies archive entries; extracts
//! `manifest.xml`, section `descriptor.xml`, and OPC metadata; decodes Whip!
//! ASCII/`ZLIB` `W2D` streams, `DWFx` XPS `FixedPage` paths and glyphs,
//! `objectDefinition.xml`/`content.xml` hierarchies and attributes, PNG/JPEG
//! thumbnails, and uncompressed HOOPS Stream Format `.w3d` shells; and reports
//! explicit pending losses for unsupported or compressed payloads.
//!
//! <!-- generated: capability dwf -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autodesk-dwf-dwf-and-dwfx)).
//! <!-- /generated: capability dwf -->

mod container;
mod decode;
mod dialect;
mod loss;
mod object_data;
mod planar;
mod stream;
mod w2d;
mod w2d_binary;
mod w2d_state;
mod w3d;
mod w3d_geom;
mod xml;
mod xps;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Autodesk `DWF` and `DWFx` codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct DwfCodec;

impl CodecBackend for DwfCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
    }

    fn is_package(members: &[&str]) -> bool {
        container::is_package(members)
    }

    fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
        container::is_package_member(name, start)
    }

    fn detect_whole_impl(
        &self,
        ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect_whole(ctx, input.view())
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        container::summary(ctx, root)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, root)
    }
}

#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wave1_tests;
#[cfg(test)]
mod wave2_tests;
