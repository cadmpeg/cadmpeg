// SPDX-License-Identifier: Apache-2.0
//! A CAD document together with its load origin.

use cadmpeg_ir::codec::write::EncodeInput;
use cadmpeg_ir::hash::Rendering;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::source_fidelity::SidecarReport;
use cadmpeg_ir::{report::decode::DecodeReport, CadIr, CadirRead, DecodeResult, SourceFidelity};
use cadmpeg_registry::Selection;
use serde::Serialize;

/// Reports of the loads that produced one input document.
#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct LoadReports<'a> {
    pub(crate) decode_report: Option<&'a DecodeReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) read_report: Option<&'a DecodeReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sidecar_stale: Option<&'a LossNote>,
}

/// Owned load reports retained by a refusal after the document is dropped.
#[derive(Debug)]
pub(crate) struct OwnedLoadReports {
    decode_report: Option<DecodeReport>,
    read_report: Option<DecodeReport>,
    sidecar_stale: Option<LossNote>,
}

impl OwnedLoadReports {
    pub(crate) fn as_ref(&self) -> LoadReports<'_> {
        LoadReports {
            decode_report: self.decode_report.as_ref(),
            read_report: self.read_report.as_ref(),
            sidecar_stale: self.sidecar_stale.as_ref(),
        }
    }
}

impl From<LoadReports<'_>> for OwnedLoadReports {
    fn from(reports: LoadReports<'_>) -> Self {
        Self {
            decode_report: reports.decode_report.cloned(),
            read_report: reports.read_report.cloned(),
            sidecar_stale: reports.sidecar_stale.cloned(),
        }
    }
}

/// A change to a document after its decode, which a write must persist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DocumentEdit {
    /// `edit --set` of these parameters.
    Parameters(Vec<String>),
    /// `edit --config` of this configuration.
    Configuration(String),
    /// The content of a CADIR input differs from the digest its decode
    /// sidecar records.
    Recorded,
}

impl DocumentEdit {
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Parameters(names) => format!("the edit of {}", names.join(", ")),
            Self::Configuration(name) => format!("the switch to configuration {name}"),
            Self::Recorded => "the edit the input holds since its decode".to_owned(),
        }
    }
}

/// A neutral document and the source information available for later export.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoadedDocument {
    /// The format-neutral document.
    pub(crate) ir: CadIr,
    /// Whether the document came from neutral JSON or a native decoder.
    pub(crate) origin: LoadOrigin,
    /// Physical byte length measured while loading the input artifact.
    pub(crate) input_bytes: u64,
    /// The `sidecar.stale` loss of a decode sidecar the load ignored.
    pub(crate) stale_sidecar: Option<LossNote>,
    /// The report of the CADIR read that loaded the document.
    pub(crate) read_report: Option<DecodeReport>,
    /// The rendering of `ir` that its decode left in the load's spool.
    pub(crate) rendering: Option<Rendering>,
    /// Whether the decode already proved `ir` within canonical bounds.
    pub(crate) bounds_clean: bool,
    /// The change a command made to `ir` after the load.
    edit: Option<DocumentEdit>,
}

/// Source information attached to a loaded document.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LoadOrigin {
    /// The document was loaded without native decode metadata.
    Neutral,
    /// The document was loaded from CADIR text without a matching sidecar,
    /// and the read retained the text of the parts it gave up (§3.3).
    Read {
        /// The read's report, for the sidecar of a document written from it.
        report: DecodeReport,
        /// The text of each given-up part.
        fidelity: Box<SourceFidelity>,
    },
    /// Decode metadata restored from a neutral document sidecar.
    Restored {
        /// What the decoder transferred and omitted.
        report: SidecarReport,
        /// Decode-time annotations and retained native records.
        fidelity: Box<SourceFidelity>,
    },
    /// The document was produced by a native decoder.
    Decoded {
        /// How the native decoder was selected.
        selection: Selection,
        /// What the decoder transferred and omitted.
        report: DecodeReport,
        /// Decode-time annotations and retained native records.
        fidelity: Box<SourceFidelity>,
    },
}

impl LoadedDocument {
    /// Creates a document from a neutral CADIR payload.
    pub(crate) const fn neutral(ir: CadIr, input_bytes: u64) -> Self {
        Self {
            ir,
            origin: LoadOrigin::Neutral,
            input_bytes,
            stale_sidecar: None,
            read_report: None,
            rendering: None,
            bounds_clean: false,
            edit: None,
        }
    }

    /// Creates a document from a CADIR read without a matching sidecar: a
    /// neutral document, or a read one where the read retained the text of
    /// a part it gave up.
    pub(crate) fn read(read: CadirRead, input_bytes: u64, stale_sidecar: Option<LossNote>) -> Self {
        let (document, mut report, fidelity) = read.without_sidecar();
        let mut loaded = Self::neutral(document, input_bytes);
        if !fidelity.retained_records().is_empty() || fidelity.has_cadir_read_losses() {
            loaded.origin = LoadOrigin::Read {
                report: DecodeReport::of_cadir_read(report.clone(), loaded.ir.scope().depth()),
                fidelity: Box::new(fidelity),
            };
        }
        report.extend(stale_sidecar.iter().cloned());
        loaded.stale_sidecar = stale_sidecar;
        loaded.with_read_report(report)
    }

    /// Creates a document from a native decode result.
    pub(crate) fn decoded(result: DecodeResult, selection: Selection, input_bytes: u64) -> Self {
        let rendering = result.rendering().cloned();
        let bounds_clean = result.bounds_clean();
        let (ir, report, fidelity) = result.into_parts();
        Self {
            ir,
            origin: LoadOrigin::Decoded {
                report,
                fidelity: Box::new(fidelity),
                selection,
            },
            input_bytes,
            stale_sidecar: None,
            read_report: None,
            rendering,
            bounds_clean,
            edit: None,
        }
    }

    /// Creates a neutral load whose matching sidecar restores decode origin.
    pub(crate) fn restored(
        ir: CadIr,
        report: SidecarReport,
        fidelity: SourceFidelity,
        input_bytes: u64,
    ) -> Self {
        Self {
            ir,
            origin: LoadOrigin::Restored {
                report,
                fidelity: Box::new(fidelity),
            },
            input_bytes,
            stale_sidecar: None,
            read_report: None,
            rendering: None,
            bounds_clean: false,
            edit: None,
        }
    }

    /// Records the report of the CADIR read that loaded the document.
    #[must_use]
    pub(crate) fn with_read_report(mut self, report: Vec<LossNote>) -> Self {
        self.read_report = Some(DecodeReport::of_cadir_read(report, self.ir.scope().depth()));
        self
    }

    /// The decode report for a command, including a nonempty CADIR read report.
    pub(crate) fn reported_decode(&self) -> Option<&DecodeReport> {
        self.decode_report().or_else(|| {
            self.read_report
                .as_ref()
                .filter(|report| !report.losses.is_empty())
        })
    }

    /// The current read's report when a sidecar supplies an earlier decode report.
    pub(crate) fn reported_read(&self) -> Option<&DecodeReport> {
        self.decode_report()
            .and(self.read_report.as_ref())
            .filter(|report| !report.losses.is_empty())
    }

    pub(crate) fn load_reports(&self) -> LoadReports<'_> {
        LoadReports {
            decode_report: self.reported_decode(),
            read_report: self.reported_read(),
            sidecar_stale: self.stale_sidecar.as_ref(),
        }
    }

    /// Returns the native decode report, when this document has decoded origin.
    pub(crate) fn decode_report(&self) -> Option<&DecodeReport> {
        match &self.origin {
            LoadOrigin::Neutral | LoadOrigin::Read { .. } => None,
            LoadOrigin::Decoded { report, .. } => Some(report),
            LoadOrigin::Restored { report, .. } => report.typed(),
        }
    }

    /// Replaces the document with `edit` of it. The decode's rendering no
    /// longer describes the document, and the encode input no longer states
    /// it unedited.
    pub(crate) fn replace_edited(&mut self, ir: CadIr, edit: DocumentEdit) {
        self.ir = ir;
        self.rendering = None;
        self.bounds_clean = false;
        self.edit = Some(edit);
    }

    /// How the document differs from the one its decode returned: the edit a
    /// command made, or [`DocumentEdit::Recorded`] where its restored
    /// fidelity records a content digest that the document no longer has
    /// (§3.1, Rule B). A document with no recorded digest has no decode to
    /// differ from.
    pub(crate) fn edit_since_decode(
        &self,
        policy: &cadmpeg_core::decode::DecodePolicy,
    ) -> Result<Option<DocumentEdit>, cadmpeg_core::CodecError> {
        if let Some(edit) = &self.edit {
            return Ok(Some(edit.clone()));
        }
        let LoadOrigin::Restored { fidelity, .. } = &self.origin else {
            return Ok(None);
        };
        if fidelity.content_digest.is_none() {
            return Ok(None);
        }
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let ctx = cadmpeg_core::decode::DecodeContext::new(
            &arena,
            policy,
            cadmpeg_core::decode::DecodeDepth::Design,
        );
        Ok(fidelity
            .edited(&ctx, &self.ir)?
            .then_some(DocumentEdit::Recorded))
    }

    /// The encode input of this document with its source fidelity. A
    /// document decoded in this process and not edited since is stated
    /// unedited.
    pub(crate) fn encode_input(&self) -> EncodeInput<'_> {
        let input = EncodeInput::new(&self.ir, self.fidelity());
        match self.origin {
            LoadOrigin::Decoded { .. } if self.edit.is_none() => input.unedited(),
            LoadOrigin::Decoded { .. }
            | LoadOrigin::Neutral
            | LoadOrigin::Read { .. }
            | LoadOrigin::Restored { .. } => input,
        }
    }

    /// Returns source fidelity, when this document has decoded origin.
    pub(crate) const fn fidelity(&self) -> Option<&SourceFidelity> {
        self.origin.fidelity()
    }
}

impl LoadOrigin {
    /// Returns source fidelity, when this origin carries it.
    pub(crate) const fn fidelity(&self) -> Option<&SourceFidelity> {
        match self {
            LoadOrigin::Neutral => None,
            LoadOrigin::Decoded { fidelity, .. }
            | LoadOrigin::Restored { fidelity, .. }
            | LoadOrigin::Read { fidelity, .. } => Some(fidelity),
        }
    }
}
