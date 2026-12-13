// SPDX-License-Identifier: Apache-2.0
//! Dialect classification of standalone transmit files.
//!
//! [`classify`] is the single construction path for the `xt:` layer. The
//! preamble `FORMAT` key selects the row. A preamble with no stream form
//! selects the binary row when its stream opens with a neutral-binary transmit
//! header. The stream schema token classifies a separate `parasolid:` layer.

use cadmpeg_core::decode::View;
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::records::text;
use cadmpeg_parasolid::xt::file::{TransmitFile, TransmitFileForm};
use cadmpeg_parasolid::xt::stream::{read as read_transmit_header, TransmitForm};
use cadmpeg_parasolid::{Carrier, OwnedSchemaToken};

use crate::loss::XtLossCode;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{XT_TRANSMIT_BINARY, XT_TRANSMIT_TEXT, XT_UNKNOWN};

/// The carrier name of the one transmit stream a file holds.
pub(crate) const STREAM_CARRIER: &str = "xt:stream";

/// The stream form a framed preamble and its stream bytes select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamForm {
    /// The neutral-binary stream. `declared` is false when the preamble names
    /// no form and the stream header selects it.
    Binary { declared: bool },
    /// The text stream.
    Text,
    /// Neither form.
    Unknown,
}

/// The stream form of `preamble` over the bytes after it.
pub(crate) fn stream_form(preamble: &TransmitFile<'_>, stream: &[u8]) -> StreamForm {
    match preamble.form {
        TransmitFileForm::Binary => StreamForm::Binary { declared: true },
        TransmitFileForm::Text => StreamForm::Text,
        TransmitFileForm::Undeclared
            if read_transmit_header(stream, TransmitForm::Transmit).is_some() =>
        {
            StreamForm::Binary { declared: false }
        }
        TransmitFileForm::Undeclared => StreamForm::Unknown,
    }
}

/// The `xt:` layer of one stream form.
pub(crate) fn classify(form: StreamForm) -> DialectMatch {
    match form {
        StreamForm::Binary { .. } => DialectMatch::admitted(XT_TRANSMIT_BINARY),
        StreamForm::Text => DialectMatch::admitted(XT_TRANSMIT_TEXT),
        StreamForm::Unknown => DialectMatch::refused(XT_UNKNOWN),
    }
}

/// The view of the transmit stream that starts at `stream_start` in `root`.
pub(crate) fn stream_view(root: View<'_>, stream_start: usize) -> View<'_> {
    let mut view = root;
    if view.seek(stream_start).is_none() {
        view.seek_to_end();
    }
    view
}

/// The neutral-binary header that the text stream at `stream_start` states,
/// or no bytes when its header tokens do not frame.
pub(crate) fn text_binary_header(root: View<'_>, stream_start: usize) -> Vec<u8> {
    text::binary_header(stream_view(root, stream_start)).unwrap_or_default()
}

/// The schema token a neutral-binary stream header declares.
pub(crate) fn stream_schema(stream: &[u8]) -> Option<OwnedSchemaToken> {
    read_transmit_header(stream, TransmitForm::Transmit)
        .and_then(|header| header.schema)
        .map(OwnedSchemaToken::from)
}

/// The `xt:` layer and, for a binary or text stream, the `parasolid:` schema
/// layer, with the losses the layers charge.
///
/// `stream` is the neutral-binary stream: the file bytes of the binary form,
/// or the binary encoding that the text form states.
pub(crate) fn layers(form: StreamForm, stream: &[u8]) -> (DialectLayers, Vec<LossNote>) {
    let mut layers = DialectLayers::of(classify(form));
    let mut losses = Vec::new();
    if form == (StreamForm::Binary { declared: false }) {
        losses.push(XtLossCode::HeaderFormatUndeclared.note(
            "the preamble names no stream form; the stream opens with a neutral-binary \
             transmit header and is read as the binary form",
        ));
    }
    if form != StreamForm::Unknown {
        let carriers: Vec<(OwnedSchemaToken, Carrier)> = stream_schema(stream)
            .map(|schema| (schema, Carrier::new(STREAM_CARRIER.to_owned())))
            .into_iter()
            .collect();
        for message in cadmpeg_parasolid::push_extras(
            &mut layers,
            cadmpeg_parasolid::extra_layers(carriers, crate::XtCodec::VERIFIED_PARASOLID_GRAMMARS),
        ) {
            losses.push(XtLossCode::SourceDialectLayerCollision.note(message));
        }
        for layer in layers.iter() {
            if let Some(message) = cadmpeg_parasolid::unverified_message(layer) {
                losses.push(XtLossCode::SourceKernelDialectUnverified.note(message));
            }
        }
    }
    (layers, losses)
}

#[cfg(test)]
mod tests;
