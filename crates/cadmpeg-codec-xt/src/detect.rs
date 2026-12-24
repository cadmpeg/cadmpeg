// SPDX-License-Identifier: Apache-2.0
//! Detection and container inspection of standalone transmit files.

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

/// The detection confidence of a byte prefix.
pub(crate) fn confidence(prefix: &[u8]) -> Confidence {
    if file::has_banner(prefix) {
        Confidence::High
    } else {
        Confidence::No
    }
}

/// The losses of the preamble lines outside the entry grammar.
pub(crate) fn preamble_losses(preamble: &TransmitFile<'_>) -> Vec<LossNote> {
    preamble
        .noncanonical_lines
        .iter()
        .map(|offset| {
            XtLossCode::HeaderMetadataNoncanonical.note(format!(
                "preamble line at byte {offset} is neither a section line nor a \
                 `KEY=value;` line; the line is not transferred"
            ))
        })
        .collect()
}

/// The preamble entries as source attributes, keyed
/// `preamble.<part>.<KEY>` by the number of their `**PART<n>;` section.
///
/// A key that repeats in one section keeps each value: the `k`-th entry with
/// that key, from the second on, takes the first free key
/// `preamble.<part>.<KEY>#<k>`.
pub(crate) fn preamble_attributes(preamble: &TransmitFile<'_>) -> BTreeMap<String, String> {
    let mut attributes = BTreeMap::new();
    for entry in &preamble.entries {
        let key = format!(
            "preamble.{}.{}",
            entry.part,
            String::from_utf8_lossy(entry.key)
        );
        let mut name = key.clone();
        let mut ordinal = 1_usize;
        while attributes.contains_key(&name) {
            ordinal += 1;
            name = format!("{key}#{ordinal}");
        }
        attributes.insert(name, String::from_utf8_lossy(entry.value).into_owned());
    }
    attributes
}

/// Inspect one transmit file.
pub(crate) fn inspect(
    _ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(root)?;
    let preamble = &opened.preamble;
    let (layers, mut losses) = opened.layers();
    losses.splice(0..0, preamble_losses(preamble));
    let preamble_entry = ContainerEntry {
        name: "preamble".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(
            VerbatimLabel::Stored,
            u64_from_index(preamble.stream_start),
        ),
        attributes: preamble_attributes(preamble),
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
    Ok(ContainerSummary::classified(
        layers,
        cadmpeg_ir::ContainerKind::Stream,
        vec![preamble_entry, stream_entry],
        losses,
        Vec::new(),
    ))
}

#[cfg(test)]
mod tests;
