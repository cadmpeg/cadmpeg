// SPDX-License-Identifier: Apache-2.0
//! A CAD document together with its load origin.

use cadmpeg_ir::codec::write::EncodeInput;
use cadmpeg_ir::document_digest::Rendering;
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
    /// What the simulation records of `--simulation` assume or leave out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) simulation: Option<&'a [LossNote]>,
}

#[derive(Debug)]
pub(crate) struct OwnedLoadReports {
    decode_report: Option<DecodeReport>,
    read_report: Option<DecodeReport>,
    sidecar_stale: Option<LossNote>,
    simulation: Option<Vec<LossNote>>,
}

impl OwnedLoadReports {
    pub(crate) fn as_ref(&self) -> LoadReports<'_> {
        LoadReports {
            decode_report: self.decode_report.as_ref(),
            read_report: self.read_report.as_ref(),
            sidecar_stale: self.sidecar_stale.as_ref(),
            simulation: self.simulation.as_deref(),
        }
    }
}

impl From<LoadReports<'_>> for OwnedLoadReports {
    fn from(reports: LoadReports<'_>) -> Self {
        Self {
            decode_report: reports.decode_report.cloned(),
            read_report: reports.read_report.cloned(),
            sidecar_stale: reports.sidecar_stale.cloned(),
            simulation: reports.simulation.map(<[LossNote]>::to_vec),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DocumentEdit {
    Parameters(Vec<String>),
    Configuration(String),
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

#[derive(Debug)]
pub(crate) struct LoadedDocument {
    pub(crate) ir: CadIr,
    pub(crate) origin: LoadOrigin,
    pub(crate) input_bytes: u64,
    pub(crate) stale_sidecar: Option<LossNote>,
    pub(crate) read_report: Option<DecodeReport>,
    rendering: Option<Rendering>,
    pub(crate) bounds_clean: bool,
    /// The losses of the simulation records that `ir` holds beside the
    /// records of its source.
    simulation: Option<Vec<LossNote>>,
    edit: Option<DocumentEdit>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LoadOrigin {
    Neutral,
    /// The document was loaded from CADIR text without a matching sidecar,
    /// and the read retained the text of the parts it gave up (§3.3).
    Read {
        report: DecodeReport,
        fidelity: Box<SourceFidelity>,
    },
    Restored {
        report: SidecarReport,
        fidelity: Box<SourceFidelity>,
    },
    Decoded {
        selection: Selection,
        report: DecodeReport,
        fidelity: Box<SourceFidelity>,
    },
}

impl LoadedDocument {
    pub(crate) const fn neutral(ir: CadIr, input_bytes: u64) -> Self {
        Self {
            ir,
            origin: LoadOrigin::Neutral,
            input_bytes,
            stale_sidecar: None,
            read_report: None,
            rendering: None,
            bounds_clean: false,
            simulation: None,
            edit: None,
        }
    }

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

    pub(crate) fn decoded(
        mut result: DecodeResult,
        selection: Selection,
        input_bytes: u64,
    ) -> Self {
        let rendering = result.take_rendering();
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
            simulation: None,
            edit: None,
        }
    }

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
            simulation: None,
            edit: None,
        }
    }

    #[must_use]
    pub(crate) fn with_read_report(mut self, report: Vec<LossNote>) -> Self {
        self.read_report = Some(DecodeReport::of_cadir_read(report, self.ir.scope().depth()));
        self
    }

    pub(crate) fn reported_decode(&self) -> Option<&DecodeReport> {
        self.decode_report().or_else(|| {
            self.read_report
                .as_ref()
                .filter(|report| !report.losses.is_empty())
        })
    }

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
            simulation: self.simulation.as_deref(),
        }
    }

    pub(crate) fn decode_report(&self) -> Option<&DecodeReport> {
        match &self.origin {
            LoadOrigin::Neutral | LoadOrigin::Read { .. } => None,
            LoadOrigin::Decoded { report, .. } => Some(report),
            LoadOrigin::Restored { report, .. } => report.typed(),
        }
    }

    pub(crate) fn replace_edited(&mut self, ir: CadIr, edit: DocumentEdit) {
        self.ir = ir;
        self.rendering = None;
        self.bounds_clean = false;
        self.edit = Some(edit);
    }

    /// Adds the records that a simulation needs. The document then no longer
    /// holds only what its source states, so no writer replays the source.
    pub(crate) fn add_simulation(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        density: Option<cadmpeg_measure::Density>,
    ) -> Result<(), cadmpeg_mechanism::MechanismError> {
        let losses = cadmpeg_mechanism::complete(ctx, &mut self.ir, density)?;
        self.rendering = None;
        self.bounds_clean = false;
        self.simulation = Some(losses);
        Ok(())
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

    /// Takes the rendering that the decode of [`Self::ir`] wrote, for one
    /// CADIR export.
    pub(crate) fn take_rendering(&mut self) -> Option<Rendering> {
        self.rendering.take()
    }

    pub(crate) fn encode_input(&self) -> EncodeInput<'_> {
        let input = EncodeInput::new(&self.ir, self.fidelity());
        match self.origin {
            LoadOrigin::Decoded { .. } if self.edit.is_none() && self.simulation.is_none() => {
                input.unedited()
            }
            LoadOrigin::Decoded { .. }
            | LoadOrigin::Neutral
            | LoadOrigin::Read { .. }
            | LoadOrigin::Restored { .. } => input,
        }
    }

    pub(crate) const fn fidelity(&self) -> Option<&SourceFidelity> {
        self.origin.fidelity()
    }
}

impl LoadOrigin {
    pub(crate) const fn fidelity(&self) -> Option<&SourceFidelity> {
        match self {
            LoadOrigin::Neutral => None,
            LoadOrigin::Decoded { fidelity, .. }
            | LoadOrigin::Restored { fidelity, .. }
            | LoadOrigin::Read { fidelity, .. } => Some(fidelity),
        }
    }
}
