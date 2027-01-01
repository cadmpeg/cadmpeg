// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Autodesk Inventor part (`.ipt`), assembly (`.iam`),
//! drawing (`.idw`), and presentation (`.ipn`) documents into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`InventorCodec`] detects Inventor Compound File Binary containers from
//! directory and root-CLSID evidence and decodes `RSe` databases, OLE
//! properties, Protein assets, external references, assembly occurrences,
//! supported design records, embedded ASM/ACIS B-rep carriers, and
//! drawing/presentation container metadata.
//!
//! <!-- generated: capability inventor -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autodesk-inventor-ipt-and-iam)).
//! <!-- /generated: capability inventor -->

mod annotation;
mod assembly;
mod compact_matrix;
mod container;
mod coverage;
mod database;
mod decode;
mod design;
mod design_v11;
mod dialect;
mod drawing;
mod external_reference;
mod feature;
#[doc(hidden)]
pub mod fuzz;
mod kernel;
mod label;
/// Byte-offset constants generated from `docs/layouts/inventor.toml`.
mod layout;
mod loss;
mod materials;
mod native;
mod pmdc;
mod presentation;
mod property_set;
mod protein;
mod reader;
mod record_identity;
mod record_issue;
mod records;
mod reference_names;
mod rse;
mod sketch;
mod streams;
mod summary;
mod units;
mod unresolved;
mod validate;

use cadmpeg_container::compound::CompoundPrefixProbe;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;
use cadmpeg_ir::{report::check::Finding, CadIr};

fn issue_detail(error: CodecError) -> Result<String, CodecError> {
    if matches!(&error, CodecError::ResourceLimit(_) | CodecError::Io(_)) {
        Err(error)
    } else {
        Ok(error.to_string())
    }
}

/// Read-only Autodesk Inventor IPT, IAM, IDW, and IPN codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct InventorCodec;

impl CodecBackend for InventorCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn validate_native(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &CadIr,
        _source: Option<&cadmpeg_ir::SourceFidelity>,
    ) -> Result<Vec<Finding>, CodecError> {
        validate::validate_native(ctx, token, ir)
    }

    fn detect_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();
        let probe = CompoundPrefixProbe::inspect(ctx, View::over_retained(prefix))?;
        let CompoundPrefixProbe::DirectoryEvidence { paths, root_class } = probe else {
            return Ok(Confidence::No);
        };
        if container::has_inventor_evidence(&paths, root_class) {
            Ok(Confidence::High)
        } else {
            Ok(Confidence::No)
        }
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        summary::summary(&container::InventorContainer::open(ctx, root)?, ctx)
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
mod test_support;

#[cfg(test)]
mod integration_tests;
