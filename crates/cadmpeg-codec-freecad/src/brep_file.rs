// SPDX-License-Identifier: Apache-2.0
//! Open CASCADE B-rep files (`.brep`, `.brp`).
//!
//! A B-rep file holds what an `FCStd` shape property stores in a side entry.
//! The decoder reads the file as the shape of a document with one
//! `Part::Feature`; the writer states every placed body in one text file.

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{
    u64_from_index, DecodeContext, DecodeDemand, DecodeDepth, ExpandSpec, View,
};
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, DecodeBody, Decoded, FormatId};
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::{ContainerKind, ContainerSummary, SourceFidelity};

use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};
use crate::dialect::brep_ids::{self, BREP_BINARY, BREP_TEXT};
use crate::FcstdCodec;

const TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
    id: BREP_TEXT,
    aliases: &["ascii"],
}];

const TEXT_MARK: &[u8] = b"CASCADE Topology V";
const BINARY_MARK: &[u8] = b"Open CASCADE Topology V";
const PROBE_BYTES: usize = 256;

#[derive(Clone, Copy)]
enum Encoding {
    Text,
    Binary,
}

/// The encoding of a B-rep file and the offset of its version line.
fn encoding(bytes: &[u8]) -> Option<(Encoding, usize)> {
    let probe = &bytes[..bytes.len().min(PROBE_BYTES)];
    let find = |mark: &[u8]| probe.windows(mark.len()).position(|window| window == mark);
    let begins = |at: usize, mark: &str| {
        std::str::from_utf8(&probe[..at])
            .is_ok_and(|start| start.trim().is_empty() || start.trim() == mark)
    };
    if let Some(at) = find(BINARY_MARK).filter(|&at| begins(at, "")) {
        return Some((Encoding::Binary, at));
    }
    find(TEXT_MARK)
        .filter(|&at| begins(at, "DBRep_DrawableShape"))
        .map(|at| (Encoding::Text, at))
}

fn admitted(bytes: &[u8]) -> Result<(Encoding, usize), CodecError> {
    encoding(bytes)
        .ok_or_else(|| CodecError::malformed("the file has no Open CASCADE B-rep version line"))
}

impl Encoding {
    fn layers(self) -> DialectLayers {
        DialectLayers::of(DialectMatch::admitted(match self {
            Self::Text => BREP_TEXT,
            Self::Binary => BREP_BINARY,
        }))
    }

    const fn entry(self) -> &'static str {
        match self {
            Self::Text => "Shape.brp",
            Self::Binary => "Shape.bin",
        }
    }
}

/// Open CASCADE B-rep file codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct BrepCodec;

impl CodecBackend for BrepCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(brep_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(match encoding(prefix.window()) {
            Some(_) => Confidence::High,
            None => Confidence::No,
        })
    }

    fn inspect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let (encoding, _) = admitted(root.window())?;
        Ok(ContainerSummary::classified(
            encoding.layers(),
            ContainerKind::Stream,
            vec![ContainerEntry {
                name: encoding.entry().to_owned(),
                role: ContainerRole::Brep,
                storage: EntryStorage::payload_only(
                    VerbatimLabel::None,
                    u64_from_index(root.window().len()),
                ),
                attributes: BTreeMap::new(),
            }],
            Vec::new(),
            Vec::new(),
        ))
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        let (encoding, start) = admitted(root.window())?;
        let mut builder = FcstdDocumentBuilder::new("Model");
        builder.add_object("Shape", "Part::Feature")?;
        builder.add_property(
            "Shape",
            "Shape",
            "Part::PropertyPartShape",
            vec![FcstdPropertyValue::attribute(
                "Part",
                "file",
                encoding.entry(),
            )],
        )?;
        let payload = ctx.retained_copy(&root.window()[start..], "hold B-rep payload")?;
        builder.add_side_entry(encoding.entry(), payload)?;
        let archive = builder.archive_bytes()?;
        let mut writer = ctx.begin_expand(ExpandSpec::Exact(u64_from_index(archive.len())))?;
        writer.write(&archive)?;
        let Decoded { mut ir, body, .. } =
            FcstdCodec.decode_impl(ctx, token, writer.finalize()?)?;
        ir.native.own_remove(token);
        ir.design = cadmpeg_ir::document::Design::default();
        ir.source = Some(SourceMeta::classified(encoding.layers(), BTreeMap::new()));
        let transferred = !ir.geometry.bodies.is_empty();
        ir.finalize();
        let mut stated = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred));
        stated.losses = body.losses;
        Ok(Decoded {
            ir,
            body: stated,
            source_fidelity: SourceFidelity::for_root(root),
        })
    }
}

impl EncoderBackend for BrepCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "BREP";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Geometry);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(TARGETS, Some(0));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        input: EncodeInput<'_>,
        _target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        crate::writer::brep::plan(ctx, input)
    }
}

#[cfg(test)]
mod tests;
