// SPDX-License-Identifier: Apache-2.0
//! Detection and container inspection of standalone transmit files.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::borrow::Cow;
use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ContainerSummary;
use cadmpeg_parasolid::xt::file::{self, TransmitFile};

use crate::dialect::StreamForm;
use crate::loss::XtLossCode;
use crate::open::open;

pub(crate) fn confidence(prefix: &[u8]) -> Confidence {
    if file::has_banner(prefix) {
        Confidence::High
    } else {
        Confidence::No
    }
}

pub(crate) fn preamble_metadata(
    preamble: &TransmitFile<'_>,
) -> Result<(BTreeMap<String, String>, Vec<LossNote>), CodecError> {
    let mut losses = preamble
        .noncanonical_lines
        .iter()
        .map(|offset| {
            XtLossCode::HeaderMetadataNoncanonical.note(format!(
                "preamble line at byte {offset} is neither a section line nor a \
                 `KEY=value;` line; the line is not transferred"
            ))
        })
        .collect();
    let mut attributes = BTreeMap::new();
    for entry in &preamble.entries {
        let key = format!(
            "preamble.{}.{}",
            entry.part,
            String::from_utf8_lossy(entry.key.as_ref())
        );
        let mut name = key.clone();
        let mut ordinal = 1_usize;
        while attributes.contains_key(&name) {
            ordinal = ordinal
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("XT preamble duplicate key count overflow"))?;
            name = format!("{key}#{ordinal}");
        }
        insert_text(&mut attributes, &name, entry.value.as_ref(), &mut losses);
    }
    Ok((attributes, losses))
}

pub(crate) fn insert_text(
    attributes: &mut BTreeMap<String, String>,
    name: &str,
    stored: &[u8],
    losses: &mut Vec<LossNote>,
) {
    let text = String::from_utf8_lossy(stored);
    if matches!(text, Cow::Owned(_)) {
        losses.push(XtLossCode::HeaderMetadataNoncanonical.note(format!(
            "the text of source attribute `{name}` is not UTF-8; U+FFFD stands for each \
             byte sequence that does not decode"
        )));
    }
    if cadmpeg_core::text::insert_attribute_text(attributes, name.to_owned(), &text) {
        losses.push(XtLossCode::HeaderMetadataNoncanonical.note(format!(
            "the control characters in the text of source attribute `{name}` are not \
             transferred"
        )));
    }
}

pub(crate) fn inspect(
    _ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(root)?;
    let preamble = &opened.preamble;
    let (preamble_attributes, mut losses) = preamble_metadata(preamble)?;
    let (layers, layer_losses) = opened.layers();
    losses.extend(layer_losses);
    let preamble_entry = ContainerEntry {
        name: "preamble".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(
            VerbatimLabel::Stored,
            u64_from_index(preamble.stream_start),
        ),
        attributes: preamble_attributes,
    };
    let mut stream_attributes = BTreeMap::new();
    if let Some(schema) = opened.schema() {
        stream_attributes.insert("parasolid_schema".to_owned(), schema);
    }
    stream_attributes.insert("offset".to_owned(), preamble.stream_start.to_string());
    let stream_entry = ContainerEntry {
        name: "stream".to_owned(),
        role: match opened.form {
            StreamForm::Text => ContainerRole::BrepText,
            StreamForm::Binary { .. } | StreamForm::Unknown => ContainerRole::ParasolidStream,
        },
        storage: EntryStorage::verbatim(
            VerbatimLabel::Stored,
            u64_from_index(opened.stored.remaining()),
        ),
        attributes: stream_attributes,
    };
    Ok(ContainerSummary::new(
        layers,
        cadmpeg_ir::ContainerKind::Stream,
        vec![preamble_entry, stream_entry],
        losses,
        Vec::new(),
    ))
}

#[cfg(test)]
mod tests;
