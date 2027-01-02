// SPDX-License-Identifier: Apache-2.0
//! Alibre compound-container classification and stream access.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compound::ledger::undecoded_streams;
use cadmpeg_container::compound::{CompoundEntry, CompoundPrefixProbe, CompoundSnapshot};
use cadmpeg_core::bytes::find;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ContainerSummary;

use crate::dialect::KernelStream;
use crate::loss::AlibreLossCode;
use crate::{properties, references};

pub(crate) const SAB_STREAM: &str = "SAB_DATA";
pub(crate) const STEP_STREAM: &str = "STEP_DATA";

pub(crate) const PARAMETER_STREAM: &str = "DESIGN_PARAMETER_DATA";
pub(crate) const CONSTITUENTS_STREAM: &str = "CONSTITUENTS";
pub(crate) const AUTOGRAPH_STREAM: &str = "AUTOGRAPH_DATA";
pub(crate) const LIGHT_CONFIGURATION_STREAM: &str = "LIGHT_CONFIGURATION_DATA";
pub(crate) const HOLE_STREAM: &str = "HOLE_OPERATIONS_DATA";
const GLOBAL_CACHE_STREAM: &str = "GLOBAL_PARAMETER_DATA_CACHE";
pub(crate) const PROPERTIES_STREAM: &str = "PROP_DATA";
pub(crate) const VERSION_STREAM: &str = "VERSION";

/// Dedicated compound stream names observed or reserved for Alibre Design 2D
/// drawing documents (`.AD_DRW`).
pub(crate) const DRAWING_STREAMS: [&str; 7] = [
    "DRAWING_DATA",
    "DRAWING_SHEET_DATA",
    "DRAWING_SHEETS_DATA",
    "SHEETS_DATA",
    "DRAWING_VIEW_DATA",
    "DRAWING_WORKSPACE_DATA",
    "DRAWING_TEMPLATE_DATA",
];

const DRAWING_STEP_MARKERS: [&[u8]; 13] = [
    b"DESIGNDRAWING(",
    b"DRAWINGWORKSPACE(",
    b"DESIGNDRAWINGWORKSPACE(",
    b"DRAWINGSTATECONTEXT(",
    b"DESIGNDRAWINGSTATECONTEXT(",
    b"DRAWINGSHEET(",
    b"DESIGNDRAWINGSHEET(",
    b"DRAWINGVIEW(",
    b"DRAWINGTEMPLATE(",
    b"STANDARDVIEW(",
    b"SECTIONVIEW(",
    b"DETAILVIEW(",
    b"AUXILIARYVIEW(",
];

const fn padded<const N: usize>(head: &[u8]) -> [u8; N] {
    let mut bytes = [0; N];
    let mut at: usize = 0;
    while at < head.len() {
        bytes[at] = head[at];
        let Some(next) = at.checked_add(1) else {
            break;
        };
        at = next;
    }
    bytes
}

const GLOBAL_CACHE_EMPTY: [u8; 20] = padded(&[]);
const PROPERTY_EMPTY: [u8; 12] = padded(&[1]);
const THREAD_EMPTY: [u8; 12] = padded(&[1, 0x56]);
const HOLE_EMPTY: [u8; 20] = padded(&[0, 0x56]);

const EMPTY_FORMS: [(&str, &[u8]); 5] = [
    (GLOBAL_CACHE_STREAM, &GLOBAL_CACHE_EMPTY),
    ("CUSTOM_ITEM_PROP_DATA", &PROPERTY_EMPTY),
    ("STANDARD_DESIGN_PROP_DATA", &PROPERTY_EMPTY),
    ("EXTERNAL_THREAD_OPERATIONS_DATA", &THREAD_EMPTY),
    (HOLE_STREAM, &HOLE_EMPTY),
];

pub(crate) fn is_empty_form(name: &str, bytes: &[u8]) -> bool {
    EMPTY_FORMS
        .iter()
        .any(|(stream, form)| name.eq_ignore_ascii_case(stream) && bytes == *form)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentKind {
    Part,
    Assembly,
    Drawing,
}

pub(crate) fn is_drawing_stream_name(path: &str) -> bool {
    DRAWING_STREAMS
        .iter()
        .any(|stream| path.eq_ignore_ascii_case(stream))
}

fn has_drawing_stream(has: impl Fn(&str) -> bool) -> bool {
    DRAWING_STREAMS.iter().any(|stream| has(stream))
}

fn has_alibre_companion(has: impl Fn(&str) -> bool) -> bool {
    has(STEP_STREAM) || has(VERSION_STREAM) || has(PROPERTIES_STREAM) || has(CONSTITUENTS_STREAM)
}

pub(crate) fn step_indicates_drawing(bytes: &[u8]) -> bool {
    if find(bytes, b"DESIGNPART(").is_some() || find(bytes, b"DESIGNASSEMBLY(").is_some() {
        return false;
    }
    let has_step_header =
        find(bytes, b"ALIBRE_SCHEMA").is_some() || find(bytes, b"ISO-10303-21").is_some();
    has_step_header
        && DRAWING_STEP_MARKERS
            .iter()
            .any(|marker| find(bytes, marker).is_some())
}

fn prefix_indicates_drawing(bytes: &[u8]) -> bool {
    step_indicates_drawing(bytes)
        || (find(bytes, b"<Repository ").is_some() && find(bytes, b"||3|").is_some())
}

/// Runs `read` in a part-scoped recovery boundary: fatal session/I/O errors
/// propagate, while malformed/truncated reads and `LimitScope::Part` refusals
/// recover and yield `None`.
pub(crate) fn readable_part<T>(
    ctx: &DecodeContext<'_>,
    read: impl FnOnce() -> Result<T, CodecError>,
) -> Result<Option<T>, CodecError> {
    Ok(ctx.run_part(read)?.ok())
}

fn classify_snapshot(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
) -> Result<Option<DocumentKind>, CodecError> {
    let has = |path: &str| snapshot.entry(path).is_some();
    if has(SAB_STREAM) && has(STEP_STREAM) {
        return Ok(Some(DocumentKind::Part));
    }
    if !has(SAB_STREAM) {
        if has_drawing_stream(has) && has_alibre_companion(has) {
            return Ok(Some(DocumentKind::Drawing));
        }
        if has(STEP_STREAM) || has(PROPERTIES_STREAM) || has(CONSTITUENTS_STREAM) {
            if let Some(entry) = snapshot.stream(VERSION_STREAM) {
                if let Some(view) = readable_part(ctx, || snapshot.open(ctx, entry))? {
                    if references::version(view)
                        .is_some_and(|record| record.kind() == references::DRAWING_KIND)
                    {
                        return Ok(Some(DocumentKind::Drawing));
                    }
                }
            }
        }
        if let Some(entry) = snapshot.stream(STEP_STREAM) {
            if let Some(view) = readable_part(ctx, || snapshot.open(ctx, entry))? {
                if step_indicates_drawing(view.window()) {
                    return Ok(Some(DocumentKind::Drawing));
                }
            }
        }
        if has(STEP_STREAM) || has(VERSION_STREAM) || has(CONSTITUENTS_STREAM) {
            if let Some(entry) = snapshot.stream(PROPERTIES_STREAM) {
                if let Some(view) = readable_part(ctx, || snapshot.open(ctx, entry))? {
                    if properties::drawing_subtype(view) == Some(properties::DRAWING_SUBTYPE) {
                        return Ok(Some(DocumentKind::Drawing));
                    }
                }
            }
        }
    }
    if has(CONSTITUENTS_STREAM) && has(STEP_STREAM) {
        return Ok(Some(DocumentKind::Assembly));
    }
    Ok(None)
}

pub(crate) fn detect_prefix(
    ctx: &DecodeContext<'_>,
    prefix: View<'_>,
) -> Result<Confidence, CodecError> {
    let probe = CompoundPrefixProbe::inspect(ctx, View::over_retained(prefix.window()))?;
    let CompoundPrefixProbe::DirectoryEvidence { paths, .. } = probe else {
        return Ok(Confidence::No);
    };
    let has = |path: &str| paths.has(path);
    if (has(SAB_STREAM) && has(STEP_STREAM)) || (has(CONSTITUENTS_STREAM) && has(STEP_STREAM)) {
        return Ok(Confidence::High);
    }
    if !has(SAB_STREAM) && has_drawing_stream(has) && has_alibre_companion(has) {
        return Ok(Confidence::High);
    }
    if !has(SAB_STREAM)
        && (has(STEP_STREAM) || has(CONSTITUENTS_STREAM))
        && (has(VERSION_STREAM) || has(PROPERTIES_STREAM))
    {
        return match CompoundSnapshot::new(ctx, View::over_retained(prefix.window())) {
            Ok(snapshot) => Ok(
                if classify_snapshot(ctx, &snapshot)? == Some(DocumentKind::Drawing) {
                    Confidence::High
                } else {
                    Confidence::No
                },
            ),
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            Err(_) => Ok(if prefix_indicates_drawing(prefix.window()) {
                Confidence::High
            } else {
                Confidence::No
            }),
        };
    }
    Ok(Confidence::No)
}

pub(crate) struct AlibreContainer<'a> {
    snapshot: CompoundSnapshot<'a>,
    kind: DocumentKind,
}

impl<'a> AlibreContainer<'a> {
    pub(crate) fn open(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, CodecError> {
        let snapshot = CompoundSnapshot::new(ctx, root)?;
        let Some(kind) = classify_snapshot(ctx, &snapshot)? else {
            return Err(CodecError::WrongFormat(
                "not an Alibre document: the compound file lacks the SAB_DATA and STEP_DATA streams of a part, the CONSTITUENTS and STEP_DATA streams of an assembly, and the drawing workspace markers of an AD_DRW drawing"
                    .into(),
            ));
        };
        Ok(Self { snapshot, kind })
    }

    pub(crate) fn kind(&self) -> DocumentKind {
        self.kind
    }

    pub(crate) fn stream(
        &self,
        ctx: &DecodeContext<'a>,
        name: &str,
    ) -> Result<View<'a>, CodecError> {
        let entry = self.snapshot.stream(name).ok_or_else(|| {
            CodecError::malformed(format_args!("Alibre document has no {name} stream"))
        })?;
        self.snapshot.open(ctx, entry)
    }

    pub(crate) fn optional_stream(
        &self,
        ctx: &DecodeContext<'a>,
        name: &str,
    ) -> Result<Option<View<'a>>, CodecError> {
        let Some(entry) = self.snapshot.stream(name) else {
            return Ok(None);
        };
        self.snapshot.open(ctx, entry).map(Some)
    }

    pub(crate) fn drawing_stream_names(&self) -> Vec<String> {
        self.snapshot
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                CompoundEntry::Stream(stream) if is_drawing_stream_name(stream.path()) => {
                    Some(stream.path().to_owned())
                }
                _ => None,
            })
            .collect()
    }

    /// The document GUID that the `VERSION` stream states, in upper case: the
    /// first GUID after the first bar of the stream. `None` when the stream is
    /// absent or states none.
    pub(crate) fn document_guid(
        &self,
        ctx: &DecodeContext<'a>,
    ) -> Result<Option<String>, CodecError> {
        Ok(readable_part(ctx, || self.stream(ctx, VERSION_STREAM))?
            .and_then(|view| version_document_guid(view.window())))
    }

    pub(crate) fn deviation_losses(&self) -> Vec<LossNote> {
        self.snapshot
            .deviation_notes(|_| false)
            .map(|note| AlibreLossCode::ContainerNoncanonical.note(note))
            .collect()
    }

    /// The loss that names the streams that hold more than their empty form and
    /// that neither every document of this kind nor `carried` accounts for.
    pub(crate) fn undecoded_streams_loss(
        &self,
        ctx: &DecodeContext<'a>,
        carried: &[&str],
    ) -> Result<Option<LossNote>, CodecError> {
        let read: &[&str] = match self.kind {
            DocumentKind::Part => &[SAB_STREAM, STEP_STREAM],
            DocumentKind::Assembly => &[STEP_STREAM],
            DocumentKind::Drawing => &[],
        };
        let fatal = std::cell::RefCell::new(None);
        let text = undecoded_streams(&self.snapshot, |entry| {
            let name = entry.path();
            if read
                .iter()
                .chain(carried)
                .any(|read| name.eq_ignore_ascii_case(read))
            {
                return true;
            }
            match readable_part(ctx, || self.stream(ctx, name)) {
                Ok(Some(view)) => is_empty_form(name, view.window()),
                Ok(None) => false,
                Err(error) => {
                    fatal.borrow_mut().get_or_insert(error);
                    false
                }
            }
        });
        if let Some(error) = fatal.into_inner() {
            return Err(error);
        }
        Ok(text.map(|text| AlibreLossCode::SourceStreamsUndecoded.note(text)))
    }

    pub(crate) fn summary(
        &self,
        classification: crate::dialect::Classification,
        kernel: Option<&KernelStream>,
    ) -> Result<ContainerSummary, CodecError> {
        self.summary_with_notes(classification, kernel, Vec::new())
    }

    pub(crate) fn summary_with_notes(
        &self,
        classification: crate::dialect::Classification,
        kernel: Option<&KernelStream>,
        extra_notes: Vec<String>,
    ) -> Result<ContainerSummary, CodecError> {
        let mut entries = self.snapshot.container_entries(classify);
        if let Some(kernel) = kernel {
            let metadata = &kernel.header.metadata;
            if let Some(entry) = entries
                .iter_mut()
                .find(|entry| entry.name.eq_ignore_ascii_case(SAB_STREAM))
            {
                insert_attribute(entry, "kernel_family", "acis");
                for (key, value) in [
                    (
                        "acis_save_format_version",
                        metadata.save_format_version.map(|value| value.to_string()),
                    ),
                    ("product_family", metadata.product_family.clone()),
                    ("product_version", metadata.product_version.clone()),
                    (
                        "header_scale",
                        metadata.scale.map(|value| value.to_string()),
                    ),
                ] {
                    if let Some(value) = value {
                        insert_attribute(entry, key, value);
                    }
                }
            }
        }
        let mut losses = self.deviation_losses();
        losses.extend(classification.kernel_loss());
        let mut notes = vec![format!(
            "CFB v{} with {} streams",
            self.snapshot.major_version(),
            entries
                .iter()
                .filter(|entry| !entry.name.is_empty())
                .count()
        )];
        notes.extend(extra_notes);
        Ok(ContainerSummary::new(
            classification.layers()?,
            cadmpeg_ir::ContainerKind::Cfb,
            entries,
            losses,
            notes,
        ))
    }
}

fn insert_attribute(entry: &mut ContainerEntry, key: &str, value: impl std::fmt::Display) {
    entry.attributes.insert(key.to_owned(), value.to_string());
}

/// The GUID after the first bar of the text of a `VERSION` stream.
fn version_document_guid(bytes: &[u8]) -> Option<String> {
    let bar = bytes.iter().position(|byte| *byte == b'|')?;
    let start = bar.checked_add(1)?;
    let end = start.checked_add(36)?;
    let candidate = std::str::from_utf8(bytes.get(start..end)?).ok()?;
    is_guid_hyphenated(candidate).then(|| candidate.to_ascii_uppercase())
}

fn classify(entry: &CompoundEntry) -> ContainerRole {
    let path = entry.path();
    if path.eq_ignore_ascii_case(SAB_STREAM) {
        return ContainerRole::AcisBinary;
    }
    if path.eq_ignore_ascii_case(STEP_STREAM) {
        return ContainerRole::RootExchange;
    }
    if path.eq_ignore_ascii_case(CONSTITUENTS_STREAM) {
        return ContainerRole::ExternalReferences;
    }
    if path.eq_ignore_ascii_case(PROPERTIES_STREAM) {
        return ContainerRole::Properties;
    }
    if path.eq_ignore_ascii_case(VERSION_STREAM) {
        return ContainerRole::Metadata;
    }
    if is_drawing_stream_name(path) {
        return ContainerRole::Document;
    }
    match entry {
        CompoundEntry::Storage(_) => ContainerRole::Storage,
        CompoundEntry::Stream(_) => ContainerRole::Stream,
    }
}

#[cfg(test)]
mod tests {
    use super::version_document_guid;

    #[test]
    fn the_document_guid_follows_the_first_bar_of_the_version_text() {
        let text = b"\x00\xa5<Repository Guid=\"0\" Name=\"C\"/>:/p/asm_box|58f88938-2D66-43CA-BFF8-892C49CE60A9||1|1";
        assert_eq!(
            version_document_guid(text).as_deref(),
            Some("58F88938-2D66-43CA-BFF8-892C49CE60A9")
        );
        assert_eq!(version_document_guid(b"no bar here"), None);
        assert_eq!(
            version_document_guid(b"a|not-a-guid-not-a-guid-not-a-guid-xx"),
            None
        );
        assert_eq!(version_document_guid(b"a|58F88938-2D66"), None);
    }
}
