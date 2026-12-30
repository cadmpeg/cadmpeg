// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `IronCAD` scene (`.ics`) and 2D drawing (`.icd`)
//! files into [`cadmpeg_ir::CadIr`].
//!
//! [`IronCadCodec`] detects `IronCAD` compound containers, inflates framed
//! streams, extracts ACIS and Parasolid bodies from `Brep Data`, places
//! decoded parts into the scene as product occurrences, and states the shapes
//! of each part as a feature history. For `.icd` 2D drawings, it classifies
//! the compound container, extracts OLE2 summary/document metadata, previews,
//! and sheet/view/referenced-scene metadata, and records explicit typed losses
//! for unmodeled 2D drawing content.
//!
//! <!-- generated: capability ironcad -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#ironcad-ics)).
//! <!-- /generated: capability ironcad -->

mod acis;
mod animation;
mod appearance;
mod binding;
mod container;
mod decode;
mod dialect;
mod document_properties;
mod drawing;
mod feature_objects;
mod frame;
#[doc(hidden)]
pub mod fuzz;
mod history;
mod hsf;
mod image_data;
mod kernel;
mod layout;
mod legacy;
mod loss;
mod meta_info;
mod parameter_table;
mod parasolid;
mod placement;
mod pmi_draft;
mod preview;
mod shape_contents;
mod shared_objects;
mod sweep;
mod tree;
mod units;
mod vba;
mod view;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `IronCAD` scene and drawing codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct IronCadCodec;

impl CodecBackend for IronCadCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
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
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, token, root)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod shape_fixtures;
#[cfg(test)]
mod test_support;
