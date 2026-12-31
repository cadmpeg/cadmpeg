// SPDX-License-Identifier: Apache-2.0
//! Reads and writes [`cadmpeg_ir::CadIr`] assemblies as `MuJoCo` MJCF models.
//!
//! [`MjcfCodec`] writes each part that moves as a body with its joints, mass,
//! and geometry, from the link model of [`cadmpeg_mechanism::robot`]. Its
//! reader lowers `<compiler>`, `<option>`, `<default>` classes, `<asset>`
//! materials and inline meshes, `<worldbody>` body trees, `<inertial>` mass
//! properties (and `inertiafromgeom` derivation from primitive and closed
//! inline mesh geoms), `<geom>` primitives and inline meshes, `<joint>` /
//! `<freejoint>` motion joints, `<equality><joint>` linear couplings,
//! `<equality><weld>` / `<equality><connect>` closed-loop constraints,
//! `<camera>` saved views, `<site>` datum frames, `<tendon><fixed>`,
//! `<contact><exclude>` / `<pair>`, `<sensor>` metadata, and `<actuator>`
//! drives into neutral CADIR millimetres, kilograms, seconds, and radians.
//!
//! <!-- generated: capability mjcf -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#mujoco-mjcf-xml-and-mjcf)).
//! <!-- /generated: capability mjcf -->

mod cameras_sites;
mod decode;
mod dialect;
mod ids;
mod inertia;
mod loss;
mod math;
mod parse;
mod writer;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, NativeDemand, View};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ContainerSummary;
use cadmpeg_mechanism::model_file::ModelFormat;

const TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
    id: dialect::registry_ids::MJCF_XML,
    aliases: &["xml"],
}];

const MODEL: ModelFormat = ModelFormat {
    id: dialect::registry_ids::FORMAT,
    title: "MJCF",
    root: "mujoco",
    name: "model",
    counted: &["body", "joint", "geom", "mesh", "actuator"],
};

fn pending() -> LossNote {
    loss::MjcfLossCode::ModelDecodePending
        .note("the bodies, joints, and geometry of the MJCF model are not read")
}

/// Codec for `MuJoCo` MJCF models.
#[derive(Debug, Default, Clone, Copy)]
pub struct MjcfCodec;

impl CodecBackend for MjcfCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(MODEL.detect(prefix.window()))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        MODEL.inspect(ctx, root, dialect::layers(), pending())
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

impl EncoderBackend for MjcfCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "MJCF";
    const DEMAND: DecodeDemand =
        DecodeDemand::at(DecodeDepth::Design).with_native(NativeDemand::None);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    const HOLDS_PHYSICS: bool = true;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(TARGETS, Some(0));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        input: EncodeInput<'_>,
        _target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        writer::plan(ctx, input.ir())
    }
}

#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod reader_tests;
#[cfg(test)]
mod wave2_tests;
