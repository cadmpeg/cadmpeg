// SPDX-License-Identifier: Apache-2.0
//! Decode glTF 2.0 mesh files.
//!
//! `.gltf` and `.glb` files are read. Coordinates turn from Y up and metres to Z up and millimetres.
//!
//! <!-- generated: capability gltf -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#gltf-20-gltf-and-glb)).
//! <!-- /generated: capability gltf -->

mod dialect;
mod read;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;
use cadmpeg_mesh::Namespaces;

/// glTF 2.0 codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct GltfCodec;

const NAMESPACES: Namespaces = Namespaces {
    definition: cadmpeg_ir::identity_namespace!("gltf", "model", "product-definition"),
    mesh: cadmpeg_ir::identity_namespace!("gltf", "model", "mesh"),
};

impl CodecBackend for GltfCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(read::confidence(prefix.window()))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        Ok(cadmpeg_mesh::inspect(read::read(ctx, root.window())?))
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        cadmpeg_mesh::decode(ctx, root, read::read(ctx, root.window())?, &NAMESPACES)
    }
}

#[cfg(test)]
mod integration_tests;
