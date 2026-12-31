// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for BRL-CAD v4 and v5 binary geometry databases (`.g`)
//! into [`cadmpeg_ir::CadIr`].
//!
//! [`BrlcadCodec`] detects BRL-CAD v5 big-endian 8-byte-aligned object
//! databases and BRL-CAD v4 128-byte granule databases while rejecting
//! unrelated binary and text formats, inspects `_GLOBAL` / `ID_IDENT` headers
//! and object/granule inventories, decodes v5 `ID_BOT` triangle meshes and
//! pure-union `ID_COMBINATION` hierarchy/transforms into validated neutral
//! CADIR, and emits typed `brlcad/*` losses for unlowered CSG primitives,
//! non-union booleans, `OpenNURBS` B-rep payloads, opaque attributes, and v4
//! bodies.
//!
//! <!-- generated: capability brlcad -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#brl-cad-g)).
//! <!-- /generated: capability brlcad -->

mod container;
mod csg;
mod csg_brep;
mod csg_extended;
mod csg_geom;
mod csg_mesh;
mod csg_planar;
mod decode;
mod dialect;
mod ids;
mod loss;
mod pnts;
mod v4;
mod v4_decode;
mod v5;
mod v5_gzip;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only BRL-CAD v4 and v5 (`.g`) geometry database codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct BrlcadCodec;

impl CodecBackend for BrlcadCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(container::detect(prefix))
    }

    fn detect_whole_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(container::detect_whole(input.view()))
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
mod csg_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wave2_tests;
