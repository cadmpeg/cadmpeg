// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `Shapr3D` workspace archives (`.shapr`) into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`Shapr3dCodec`] detects `Shapr3D` ZIP archives and raw `SQLite` 3 files,
//! inspects their container layout, reads workspace tables and `Settings`
//! entries, transfers Parasolid bodies through the shared `cadmpeg_parasolid`
//! XT layer, attaches item names, visibility, folders, materials, unbaked
//! placements, and document units, decodes sketches, constraints, and legacy
//! construction geometry, and decodes parametric history trees with core
//! typed operations and native fallbacks.
//!
//! <!-- generated: capability shapr3d -->
//! Support: L4 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#shapr3d-shapr)).
//! <!-- /generated: capability shapr3d -->

mod bodies;
mod container;
mod decode;
mod dialect;
mod history;
mod ids;
mod items;
mod loss;
mod material;
mod msgpack;
mod names;
mod sketch;
mod sqlite;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `Shapr3D` workspace archive codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct Shapr3dCodec;

impl CodecBackend for Shapr3dCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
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
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod integration_tests_replay;
#[cfg(test)]
mod old_cmp;
#[cfg(test)]
mod test_support;
