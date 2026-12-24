// SPDX-License-Identifier: Apache-2.0
//! Detection and container inspection of standalone transmit files.

use std::borrow::Cow;
use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ContainerSummary;
use cadmpeg_parasolid::xt::file::{self, PreambleError, TransmitFile};

use crate::dialect::{self, StreamForm};
use crate::loss::XtLossCode;

/// The detection confidence of a byte prefix.
pub(crate) fn confidence(prefix: &[u8]) -> Confidence {
    if file::has_banner(prefix) {
        Confidence::High
    } else {
        Confidence::No
    }
}

/// The framed preamble of `bytes`, or the refusal that names why none frames.
pub(crate) fn preamble(bytes: &[u8]) -> Result<TransmitFile<'_>, CodecError> {
    file::read(bytes).map_err(|error| match error {
        PreambleError::BannerMismatch => CodecError::WrongFormat(
            "not a Parasolid transmit file: the banner lines are absent".to_owned(),
        ),
        PreambleError::EndOfHeaderMissing => CodecError::malformed(
            "Parasolid transmit file: no end-of-header line follows the banner lines",
        ),
    })
}

/// The preamble entries as source attributes, keyed
/// `preamble.<part>.<KEY>` by the number of their `**PART<n>;` section, and the
/// losses of the preamble text that they do not state.
///
/// A key that repeats in one section keeps each value: the `k`-th entry with
/// that key, from the second on, takes the first free key
/// `preamble.<part>.<KEY>#<k>`.
pub(crate) fn preamble_metadata(
    preamble: &TransmitFile<'_>,
) -> (BTreeMap<String, String>, Vec<LossNote>) {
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
            String::from_utf8_lossy(entry.key)
        );
        let mut name = key.clone();
        let mut ordinal = 1_usize;
        while attributes.contains_key(&name) {
            ordinal += 1;
            name = format!("{key}#{ordinal}");
        }
        insert_text(&mut attributes, &name, entry.value, &mut losses);
    }
    (attributes, losses)
}

/// Puts the header text `stored` into `attributes` under `name`, and charges
/// what the attribute does not keep of it.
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

/// Inspect one transmit file.
pub(crate) fn inspect(
    _ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let preamble = preamble(root.window())?;
    let stream = dialect::stream_view(root, preamble.stream_start).unread();
    let form = dialect::stream_form(&preamble, stream);
    let text_header;
    let binary_header = if form == StreamForm::Text {
        text_header = dialect::text_binary_header(root, preamble.stream_start);
        &text_header[..]
    } else {
        stream
    };
    let (layers, layer_losses) = dialect::layers(form, binary_header);
    let (preamble_attributes, mut losses) = preamble_metadata(&preamble);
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
    if let Some(schema) = dialect::stream_schema(binary_header) {
        stream_attributes.insert("parasolid_schema".to_owned(), schema.to_string());
    }
    stream_attributes.insert("offset".to_owned(), preamble.stream_start.to_string());
    let stream_entry = ContainerEntry {
        name: "stream".to_owned(),
        role: match form {
            StreamForm::Text => ContainerRole::BrepText,
            StreamForm::Binary { .. } | StreamForm::Unknown => ContainerRole::ParasolidStream,
        },
        storage: EntryStorage::verbatim(VerbatimLabel::Stored, u64_from_index(stream.len())),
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
