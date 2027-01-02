// SPDX-License-Identifier: Apache-2.0
//! `ProSTEP` iViP EDMD / IDX detection, admission, and container summary.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::BTreeMap;

use cadmpeg_core::container::{
    ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect;
use crate::loss::IdxLossCode;
use crate::xml::{self, ParsedIdx};

const DOCUMENT_ENTRY_NAME: &str = "document.idx";

// resource-cap: MAX_IDX_XML_BYTES = 2
pub(crate) const MAX_IDX_XML_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn detect(prefix: &[u8]) -> Confidence {
    xml::detect_prefix(prefix)
}

pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    match xml::detect_prefix(bytes) {
        Confidence::High => Ok(Confidence::High),
        Confidence::Medium => {
            if u64_from_index(bytes.len()) > MAX_IDX_XML_BYTES {
                return Ok(Confidence::Medium);
            }
            match xml::parse_document(ctx, bytes, true) {
                Ok(_) => Ok(Confidence::High),
                Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
                Err(_) => Ok(Confidence::No),
            }
        }
        Confidence::Low | Confidence::No => Ok(Confidence::No),
    }
}

pub(crate) fn parse_root(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    header_only: bool,
) -> Result<ParsedIdx, CodecError> {
    let bytes = root.window();
    if xml::detect_prefix(bytes) == Confidence::No {
        return Err(CodecError::WrongFormat(
            "input is not a ProSTEP iViP EDMD / IDX `<EDMDDataSet>` XML document".into(),
        ));
    }
    if u64_from_index(bytes.len()) > MAX_IDX_XML_BYTES {
        return Err(CodecError::malformed(format!(
            "IDX document exceeds admission size bound ({MAX_IDX_XML_BYTES} bytes)"
        )));
    }
    xml::parse_document(ctx, bytes, header_only)
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let parsed = parse_root(ctx, root, true)?;
    let mut losses = parsed.losses.clone();
    if parsed.header.version.is_none() {
        losses.push(unknown_version_loss(&parsed));
    }
    let declared = collect_declared(&parsed);
    let size = u64_from_index(root.window().len());

    let mut attrs = BTreeMap::new();
    if let Some(ref version) = parsed.header.version_raw {
        attrs.insert("version".to_owned(), version.clone());
    }
    if let Some(ref unit) = parsed.header.global_unit_token {
        attrs.insert("global_unit_length".to_owned(), unit.clone());
    }
    if let Some(ref tx) = parsed.process_instruction.kind {
        attrs.insert("transaction".to_owned(), tx.label().to_owned());
    }
    if !parsed.root_sections.is_empty() {
        attrs.insert("sections".to_owned(), parsed.root_sections.join(","));
    }

    let entries = vec![ContainerEntry {
        name: DOCUMENT_ENTRY_NAME.to_owned(),
        role: ContainerRole::Document,
        storage: EntryStorage::Verbatim {
            label: VerbatimLabel::None,
            size: VerbatimSize::Exact(size),
        },
        attributes: attrs,
    }];

    Ok(ContainerSummary::new(
        dialect::layers(parsed.header.version, declared),
        ContainerKind::Flat,
        entries,
        losses,
        Vec::new(),
    ))
}

pub(crate) fn collect_declared(parsed: &ParsedIdx) -> Vec<(NonBlankString, String)> {
    let mut declared = Vec::new();
    if let Some(ref ver) = parsed.header.version_raw {
        declared.push((cadmpeg_core::nonblank_const!("version"), ver.clone()));
    }
    if let Some(version) = parsed.header.version {
        declared.push((
            cadmpeg_core::nonblank_const!("schema_family"),
            version.label().to_owned(),
        ));
    }
    if let Some(ref unit) = parsed.header.global_unit_token {
        declared.push((
            cadmpeg_core::nonblank_const!("global_unit_length"),
            unit.clone(),
        ));
    }
    if let Some(ref sys) = parsed.header.creator_system {
        declared.push((cadmpeg_core::nonblank_const!("creator_system"), sys.clone()));
    }
    if let Some(ref tx) = parsed.process_instruction.kind {
        declared.push((
            cadmpeg_core::nonblank_const!("transaction"),
            tx.label().to_owned(),
        ));
    }
    if !parsed.root_sections.is_empty() {
        declared.push((
            cadmpeg_core::nonblank_const!("sections"),
            parsed.root_sections.join(","),
        ));
    }
    declared
}

pub(crate) fn unknown_version_loss(parsed: &ParsedIdx) -> cadmpeg_ir::report::loss::LossNote {
    match &parsed.header.version_raw {
        Some(raw) => IdxLossCode::UnknownVersion.note(format!(
            "IDX `<Header>/<Version>` value `{raw}` is not a recognized v2/v3/v4/v4.5 schema revision; decoded under v4.5 grammar"
        )),
        None => IdxLossCode::UnknownVersion.note(
            "IDX `<Header>/<Version>` is absent; decoded under v4.5 grammar",
        ),
    }
}
