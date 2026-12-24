// SPDX-License-Identifier: Apache-2.0
//! Stream-kind detection and container inspection for bare ASM streams.

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};

use cadmpeg_asm::acis_header;
use cadmpeg_asm::asm_header;
use cadmpeg_asm::kernel_header::{BinaryHeader, KernelFamily, KernelHeader};
use cadmpeg_asm::sat;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::ContainerSummary;
use std::collections::BTreeMap;

use crate::dialect::{RecordStreamStart, StreamEvidence, TextEvidence};

/// The stream encoding a byte prefix selects.
#[derive(Debug)]
pub(crate) enum StreamKind {
    /// An `ASM BinaryFile4`, `ASM BinaryFile8` or `ACIS BinaryFile` SAB.
    Binary(BinaryHeader),
    /// Text header lines.
    Text,
}

pub(crate) fn classify(prefix: &[u8]) -> Option<StreamKind> {
    if let Some(header) = BinaryHeader::parse(prefix) {
        return Some(StreamKind::Binary(header));
    }
    if looks_like_text_stream(prefix) {
        return Some(StreamKind::Text);
    }
    None
}

/// Whether the prefix opens like a text stream: a first line of four ASCII
/// words, with integers in the save-format, reference-index and flags slots.
/// The unused record-count word is descriptive metadata.
fn looks_like_text_stream(prefix: &[u8]) -> bool {
    let prefix = &prefix[sat::text_header_start(prefix)..];
    if !sat::has_text_magic(prefix) {
        return false;
    }
    let Some(line_end) = prefix.iter().position(|byte| *byte == b'\n') else {
        return false;
    };
    let mut fields = prefix[..line_end]
        .split(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
        .filter(|field| !field.is_empty());
    for index in 0..4 {
        let Some(field) = fields.next() else {
            return false;
        };
        if index != 1 && !std::str::from_utf8(field).is_ok_and(|field| field.parse::<i64>().is_ok())
        {
            return false;
        }
    }
    if fields.next().is_some() {
        return false;
    }
    // The first header line is the discriminant. Product metadata does not
    // control admission; its own newline is checked by the text parser.
    prefix.get(line_end + 1).is_some()
}

pub(crate) fn confidence(prefix: &[u8]) -> Confidence {
    if asm_header::has_asm_magic(prefix) || acis_header::has_acis_magic(prefix) {
        Confidence::High
    } else if looks_like_text_stream(prefix) {
        Confidence::Medium
    } else {
        Confidence::No
    }
}

pub(crate) fn header_attributes(
    header: &KernelHeader,
    family: KernelFamily,
    attributes: &mut BTreeMap<String, String>,
) {
    for (key, value) in [
        (
            "acis_save_format_version",
            header.save_format_version.map(u64::from),
        ),
        ("kernel_entity_count", header.entity_count),
        ("kernel_flags", header.flags),
    ] {
        if let Some(value) = value {
            attributes.insert(key.to_owned(), value.to_string());
        }
    }
    for (key, value) in [
        ("product_family", header.product_family.as_deref()),
        ("product_version", header.product_version.as_deref()),
        ("save_date", header.save_date.as_deref()),
        ("kernel_family", Some(family.token())),
    ] {
        if let Some(value) = value {
            attributes.insert(key.to_owned(), value.to_owned());
        }
    }
}

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let bytes = root.window();
    let mut attributes = BTreeMap::new();
    let mut notes = Vec::new();
    let mut losses = Vec::new();
    let Some(kind) = classify(bytes) else {
        return Err(CodecError::WrongFormat(
            "not an ASM stream: no binary magic and no text header lines".to_string(),
        ));
    };
    // Inspect classifies from the same evidence decode would read, so the two
    // report the same `sat:` row and the same admission for the same bytes.
    let (matched, kernel) = match &kind {
        StreamKind::Binary(header) => {
            crate::loss::binary_header_losses(&header.metadata, &mut losses);
            header_attributes(&header.metadata, header.family, &mut attributes);
            if header.metadata.has_history_partition() {
                notes.push(
                    "the stream declares a construction-history partition; decode reads \
                         the solved partition"
                        .to_owned(),
                );
            }
            crate::dialect::layers(&StreamEvidence::Binary {
                header,
                stream: RecordStreamStart::find(bytes, header),
            })
        }
        StreamKind::Text => {
            // The kernel header is bound here so the evidence can borrow it
            // past the arm that built it.
            let parsed = match sat::parse(ctx, bytes) {
                Ok(stream) => Ok((stream.header.as_kernel_header(), stream)),
                Err(cadmpeg_asm::stream_error::StreamFailure::Resource(error)) => {
                    return Err(error.into());
                }
                Err(cadmpeg_asm::stream_error::StreamFailure::Operation(error)) => {
                    return Err(error.into_codec_error());
                }
                Err(error) => Err(error),
            };
            let text = match &parsed {
                Ok((kernel, stream)) => {
                    crate::loss::text_stream_losses(
                        stream.header.diagnostics.iter().chain(&stream.framing),
                        stream
                            .unread
                            .as_ref()
                            .filter(|_| stream.unread_stream_layout)
                            .map(|span| span.start),
                        &mut losses,
                    );
                    header_attributes(kernel, stream.terminator, &mut attributes);
                    let scale = match stream.header.units() {
                        sat::TextUnits::Declared(scale) => Some(scale.get().to_string()),
                        sat::TextUnits::Unspecified => None,
                    };
                    let terminator = if stream.has_terminator_line {
                        Some(stream.terminator.end_record().to_owned())
                    } else {
                        None
                    };
                    let records = Some(stream.records.len().to_string());
                    for (key, value) in [
                        ("scale", scale),
                        ("records", records),
                        ("terminator", terminator),
                    ]
                    .into_iter()
                    .filter_map(|(key, value)| Some((key, value?)))
                    {
                        attributes.insert(key.to_owned(), value);
                    }
                    Some(TextEvidence {
                        branch: stream.terminator,
                        header: kernel,
                    })
                }
                Err(error) => {
                    notes.push(format!("text stream does not parse: {error}"));
                    None
                }
            };
            let evidence = StreamEvidence::Text(text);
            crate::dialect::layers(&evidence)
        }
    };
    if let Some(loss) = crate::dialect::dialect_loss(&kernel) {
        losses.push(loss);
    }
    Ok(ContainerSummary::classified(
        cadmpeg_core::dialect::DialectLayers::of(matched).with(kernel)?,
        cadmpeg_ir::ContainerKind::Stream,
        vec![ContainerEntry {
            name: "stream".to_string(),
            role: match kind {
                StreamKind::Binary(header) => match header.family {
                    KernelFamily::Asm => ContainerRole::Brep,
                    KernelFamily::Acis => ContainerRole::AcisBinary,
                },
                StreamKind::Text => ContainerRole::BrepText,
            },
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                cadmpeg_core::decode::u64_from_index(bytes.len()),
            ),
            attributes,
        }],
        losses,
        notes,
    ))
}

#[cfg(test)]
mod tests;
