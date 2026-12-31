// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Autodesk FBX binary and ASCII (`.fbx`) 3D scene and
//! mesh files into [`cadmpeg_ir::CadIr`].
//!
//! [`FbxCodec`] detects binary FBX streams (both 32-bit `< 7500` and 64-bit
//! `>= 7500` node record encodings) and ASCII FBX node trees, parses
//! `FBXHeaderExtension`, `GlobalSettings`, `Objects` (`Geometry`, `Model`, and
//! inventory of unlowered domains), and `Connections`, triangulates polygon
//! meshes (`Vertices` and bitwise-NOT-terminated `PolygonVertexIndex`),
//! converts `UnitScaleFactor` (centimeters) into millimeters, and lowers the
//! scene hierarchy and local transforms into neutral CADIR v11 with explicit
//! typed `fbx/*` losses for unlowered domains.
//!
//! <!-- generated: capability fbx -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#fbx-fbx)).
//! <!-- /generated: capability fbx -->

mod ascii;
mod ast;
mod binary;
mod camera;
mod decode;
mod detect;
mod dialect;
mod layers;
mod loss;
mod materials;
mod metadata;
mod nurbs;
mod subdiv;
mod trim_nurbs;
mod xform;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Autodesk FBX binary and ASCII (`.fbx`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct FbxCodec;

impl CodecBackend for FbxCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(detect::detect(prefix.window()))
    }

    fn detect_whole_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(detect::detect_whole(input.view().window()))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        decode::inspect(ctx, root)
    }

    fn classify_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<Option<DialectLayers>, CodecError> {
        decode::classify(ctx, root).map(Some)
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
mod wave1_tests;
#[cfg(test)]
mod wave2_tests;
