// SPDX-License-Identifier: Apache-2.0
//! The transmit stream of a standalone file: its preamble, its form, and the
//! header that classifies it.

use std::borrow::Cow;

use cadmpeg_core::decode::View;
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::records::primary::bare;
use cadmpeg_parasolid::records::text;
use cadmpeg_parasolid::xt::file::{self, PreambleError, TransmitFile, TransmitFileForm};
use cadmpeg_parasolid::xt::stream::{read as read_transmit_header, TransmitForm};

use crate::dialect::{self, StreamForm};

/// One transmit file, opened to its stream.
pub(crate) struct OpenedStream<'a> {
    pub(crate) preamble: TransmitFile<'a>,
    /// The stream as the file stores it.
    pub(crate) stored: View<'a>,
    /// Whether the stored stream is bare binary.
    pub(crate) bare: bool,
    pub(crate) form: StreamForm,
    /// Neutral-binary bytes that open with the transmit header of the stream:
    /// the stored bytes of a neutral-binary stream, or the header that a text
    /// or bare-binary stream states.
    neutral: Cow<'a, [u8]>,
}

impl OpenedStream<'_> {
    /// The dialect layers of the stream, with the losses they charge.
    pub(crate) fn layers(&self) -> (DialectLayers, Vec<LossNote>) {
        dialect::layers(self.form, &self.neutral)
    }

    /// The schema token of the stream.
    pub(crate) fn schema(&self) -> Option<String> {
        dialect::stream_schema(&self.neutral).map(|schema| schema.to_string())
    }

    /// The description of the transmit header.
    pub(crate) fn description(&self) -> Option<String> {
        read_transmit_header(&self.neutral, TransmitForm::Transmit)
            .map(|header| String::from_utf8_lossy(header.description).into_owned())
    }
}

/// Opens the transmit file `root`, or refuses a file whose preamble does not
/// frame.
pub(crate) fn open(root: View<'_>) -> Result<OpenedStream<'_>, CodecError> {
    let preamble = file::read(root.window()).map_err(|error| match error {
        PreambleError::BannerMismatch => CodecError::WrongFormat(
            "not a Parasolid transmit file: the banner lines are absent".to_owned(),
        ),
        PreambleError::EndOfHeaderMissing => CodecError::malformed(
            "Parasolid transmit file: no end-of-header line follows the banner lines",
        ),
    })?;
    let mut stored = root;
    if stored.seek(preamble.stream_start).is_none() {
        stored.seek_to_end();
    }
    let bare_header = if preamble.form == TransmitFileForm::Text {
        None
    } else {
        bare::binary_header(stored.unread())
    };
    let bare = bare_header.is_some();
    let neutral = if preamble.form == TransmitFileForm::Text {
        Cow::Owned(text::binary_header(stored).unwrap_or_default())
    } else {
        bare_header.map_or(Cow::Borrowed(stored.unread()), Cow::Owned)
    };
    let form = dialect::stream_form(&preamble, &neutral);
    Ok(OpenedStream {
        preamble,
        stored,
        bare,
        form,
        neutral,
    })
}
