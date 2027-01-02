// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for standalone CATIA V5 Graphical Representation (`.cgr`)
//! files into [`cadmpeg_ir::CadIr`].
//!
//! [`CgrCodec`] detects `V5_CFV2` containers whose outer `CATIA_V5 CB0001`
//! stream directory catalogues `SceneGraph` without `Data` or a non-tree
//! `MainDataStream`, reconstructs outer logical streams under decode resource
//! ceilings, extracts `CATPropertySets`, `CATPreview`, and `FINJPL` storage
//! metadata, decodes nested `V5_CFV2` stores and `A3 FF` / `62 00` scene trees
//! (surface kinds `FF FF 02 00 01` and `FF FF 00 00 01`, wire kind
//! `FF FF 02 00 00`, shading normals, face colours, and edge polylines), and
//! reports unread content as explicit losses.
//!
//! <!-- generated: capability cgr -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#catia-graphical-representation-cgr)).
//! <!-- /generated: capability cgr -->

mod container;
mod decode;
mod dialect;
mod loss;
mod metadata;
mod scene_graph;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only CATIA V5 Graphical Representation (`.cgr`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct CgrCodec;

impl CodecBackend for CgrCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(container::detect(prefix.window()))
    }

    fn detect_whole_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(container::detect(input.view().window()))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        decode::summary(ctx, root)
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
