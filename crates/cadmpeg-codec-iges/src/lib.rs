// SPDX-License-Identifier: Apache-2.0
//! Read and write IGES files through [`cadmpeg_ir::CadIr`].
//!
//! Decode handles Fixed ASCII, Compressed ASCII, and Binary IGES streams across
//! declared specification versions, with semantic verification on 5.1, 5.2, and
//! 5.3. Encode replays unchanged source images byte for byte and emits verified
//! Fixed ASCII for versions 4.0 through 5.3.
//!
//! <!-- generated: capability iges -->
//! Support: L9 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#iges)).
//! <!-- /generated: capability iges -->

mod attribute_table;
mod binary;
mod card;
mod compressed;
mod dialect;
mod directory;
mod entities;
mod error;
mod global;
mod graph;
mod ids;
/// Byte-offset constants generated from `docs/layouts/iges.toml`.
mod layout;
mod loss;
mod native;
mod parameter;
mod profile;
mod reader;
mod representation;
mod version;
mod writer;

#[doc(hidden)]
pub mod fuzz;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, View};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

const SOURCE_IMAGE_ID: &str = "iges:file:source-image#0";

/// IGES specification version selected for semantic output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgesVersion {
    /// IGES 5.3 Fixed ASCII.
    V5_3,
    /// IGES 5.2 Fixed ASCII.
    V5_2,
    /// IGES 5.1 Fixed ASCII.
    V5_1,
    /// IGES 5.0 Fixed ASCII.
    V5_0,
    /// IGES 4.0 Fixed ASCII.
    V4_0,
}

macro_rules! writer_vocabulary {
    ($(#[$all_meta:meta])* $count:literal; $($variant:ident),+ $(,)?) => {
        $(#[$all_meta])*
        const ALL: [Self; $count] = [$(Self::$variant),+];
        /// The generic encoder view projected from [`Self::ALL`].
        const TARGETS: &'static [TargetDescriptor] = &[
            $(Self::$variant.descriptor()),+
        ];
    };
}

impl IgesVersion {
    writer_vocabulary!(
        /// Every version this writer can emit, in registry order.
        ///
        /// The same invocation projects the generic encoder catalog, so adding
        /// a typed version cannot omit its target descriptor. The writer emits
        /// only the verified Fixed ASCII rows. Each bare version is an alias,
        /// and 5.3 is the cross-format default.
        5;
        V4_0,
        V5_0,
        V5_1,
        V5_2,
        V5_3
    );

    /// The typed write-target catalog row for this version.
    #[must_use]
    pub const fn descriptor(self) -> TargetDescriptor {
        let aliases = match self {
            Self::V4_0 => &["4.0"].as_slice(),
            Self::V5_0 => &["5.0"].as_slice(),
            Self::V5_1 => &["5.1"].as_slice(),
            Self::V5_2 => &["5.2"].as_slice(),
            Self::V5_3 => &["5.3"].as_slice(),
        };
        TargetDescriptor {
            id: dialect::fixed_ascii_id(self),
            aliases,
        }
    }

    const fn name(self) -> &'static str {
        version::VersionFlag::from_write_version(self).name()
    }

    const fn global_flag(self) -> u8 {
        match self {
            Self::V4_0 => 6,
            Self::V5_0 => 8,
            Self::V5_1 => 9,
            Self::V5_2 => 10,
            Self::V5_3 => 11,
        }
    }
}

/// Codec for IGES files.
#[derive(Debug, Default, Clone, Copy)]
pub struct IgesCodec;

impl CodecBackend for IgesCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();

        Ok(representation::confidence(prefix))
    }

    fn detect_whole_impl(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        input: cadmpeg_core::decode::WholeInput<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let bytes = input.view().window();
        let prefix = representation::confidence(bytes);
        if prefix > Confidence::No {
            return Ok(prefix);
        }
        Ok(if card::whole_file_fixed_ascii(bytes) {
            Confidence::Medium
        } else {
            Confidence::No
        })
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let representation = representation::classify_whole(root.window())?
            .ok_or_else(|| CodecError::WrongFormat("unrecognized IGES representation".into()))?;
        match representation {
            representation::Representation::FixedAscii => {
                reader::inspect(ctx, root.window(), representation, root.window().len())
            }
            representation::Representation::CompressedAscii => {
                let normalized = compressed::normalize(root.window())?;
                reader::inspect(ctx, &normalized, representation, root.window().len())
            }
            representation::Representation::Binary => {
                let normalized = binary::normalize(root.window())?;
                reader::inspect(ctx, &normalized, representation, root.window().len())
            }
        }
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        let representation = representation::classify_whole(root.window())?
            .ok_or_else(|| CodecError::WrongFormat("unrecognized IGES representation".into()))?;
        match representation {
            representation::Representation::FixedAscii => {
                reader::decode(root.window(), root.window(), representation, ctx, token)
            }
            representation::Representation::CompressedAscii => {
                let (normalized, repeated) = compressed::expand(root.window())?;
                let mut decoded =
                    reader::decode(&normalized, root.window(), representation, ctx, token)?;
                for record in &repeated {
                    let loss = record.give_up(ctx, root, &mut decoded)?;
                    decoded.body.losses.push(loss);
                }
                Ok(decoded)
            }
            representation::Representation::Binary => {
                let normalized = binary::normalize(root.window())?;
                reader::decode(&normalized, root.window(), representation, ctx, token)
            }
        }
    }
}

impl EncoderBackend for IgesCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "IGES";
    /// Writes B-rep and product data only; design arenas are refused, not
    /// read.
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Geometry);
    const REUSES_SOURCE: bool = true;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(IgesVersion::TARGETS, Some(4));

    fn plan_resolved(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        writer::target::plan(ctx, token, input, &target)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
