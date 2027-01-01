// SPDX-License-Identifier: Apache-2.0
//! A CAD document together with its load origin.

use cadmpeg_ir::codec::write::EncodeInput;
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
    pub(crate) content: Content,
    pub(crate) input_bytes: u64,
    pub(crate) stale_sidecar: Option<LossNote>,
    pub(crate) read_report: Option<DecodeReport>,
    /// The losses of the simulation records that the document holds beside
    /// the records of its source.
    simulation: Option<Vec<LossNote>>,
    edit: Option<DocumentEdit>,
}

/// A document with what its load kept of the source.
#[derive(Debug)]
pub(crate) enum Content {
    Neutral(CadIr),
    /// The document was loaded from CADIR text without a matching sidecar,
    /// and the read retained the text of the parts it gave up (§3.3).
    Read {
        ir: CadIr,
        report: DecodeReport,
        fidelity: Box<SourceFidelity>,
    },
    Restored {
        ir: CadIr,
        report: SidecarReport,
        fidelity: Box<SourceFidelity>,
    },
    Decoded {
        selection: Selection,
        result: Box<DecodeResult>,
    },
}

impl LoadedDocument {
    pub(crate) const fn new(content: Content, input_bytes: u64) -> Self {
        Self {
            content,
            input_bytes,
            stale_sidecar: None,
            read_report: None,
            simulation: None,
            edit: None,
        }
    }

    pub(crate) fn read(read: CadirRead, input_bytes: u64, stale_sidecar: Option<LossNote>) -> Self {
        let (ir, mut report, fidelity) = read.without_sidecar();
        let content = if !fidelity.retained_records().is_empty() || fidelity.has_cadir_read_losses()
        {
            Content::Read {
                report: DecodeReport::of_cadir_read(report.clone(), ir.scope().depth()),
                ir,
                fidelity: Box::new(fidelity),
            }
        } else {
            Content::Neutral(ir)
        };
        report.extend(stale_sidecar.iter().cloned());
        let mut loaded = Self::new(content, input_bytes);
        loaded.stale_sidecar = stale_sidecar;
        loaded.with_read_report(report)
    }

    pub(crate) fn decoded(result: DecodeResult, selection: Selection, input_bytes: u64) -> Self {
        Self::new(
            Content::Decoded {
                selection,
                result: Box::new(result),
            },
            input_bytes,
        )
    }

    pub(crate) fn restored(
        ir: CadIr,
        report: SidecarReport,
        fidelity: SourceFidelity,
        input_bytes: u64,
    ) -> Self {
        Self::new(
            Content::Restored {
                ir,
                report,
                fidelity: Box::new(fidelity),
            },
            input_bytes,
        )
    }

    pub(crate) fn ir(&self) -> &CadIr {
        self.content.ir()
    }

    /// The document for a change, which ends what its decode found of it
    /// ([`DecodeResult::ir_mut`]).
    pub(crate) fn ir_mut(&mut self) -> &mut CadIr {
        match &mut self.content {
            Content::Neutral(ir) | Content::Read { ir, .. } | Content::Restored { ir, .. } => ir,
            Content::Decoded { result, .. } => result.ir_mut(),
        }
    }

    pub(crate) fn into_ir(self) -> CadIr {
        match self.content {
            Content::Neutral(ir) | Content::Read { ir, .. } | Content::Restored { ir, .. } => ir,
            Content::Decoded { result, .. } => result.into_parts().0,
        }
    }

    #[must_use]
    pub(crate) fn with_read_report(mut self, report: Vec<LossNote>) -> Self {
        self.read_report = Some(DecodeReport::of_cadir_read(
            report,
            self.ir().scope().depth(),
        ));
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
        match &self.content {
            Content::Neutral(_) | Content::Read { .. } => None,
            Content::Decoded { result, .. } => Some(result.report()),
            Content::Restored { report, .. } => report.typed(),
        }
    }

    pub(crate) fn replace_edited(&mut self, ir: CadIr, edit: DocumentEdit) {
        *self.ir_mut() = ir;
        self.edit = Some(edit);
    }

    /// Replaces a document of meshes by its bodies, and adds the losses of the
    /// change to the report of its decode.
    pub(crate) fn replace_by_bodies(&mut self, ir: CadIr, losses: Vec<LossNote>) {
        *self.ir_mut() = ir;
        if let Content::Decoded { result, .. } = &mut self.content {
            result.report_mut().losses.extend(losses);
        }
    }

    /// Adds the records that a simulation needs. The document then no longer
    /// holds only what its source states, so no writer replays the source.
    pub(crate) fn add_simulation(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        density: Option<cadmpeg_measure::Density>,
    ) -> Result<(), cadmpeg_mechanism::MechanismError> {
        let losses = cadmpeg_mechanism::complete(ctx, self.ir_mut(), density)?;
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
        let Content::Restored { ir, fidelity, .. } = &self.content else {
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
        Ok(fidelity.edited(&ctx, ir)?.then_some(DocumentEdit::Recorded))
    }

    pub(crate) fn encode_input(&self) -> EncodeInput<'_> {
        match &self.content {
            Content::Decoded { result, .. } => EncodeInput::of_decode(result),
            Content::Neutral(_) | Content::Read { .. } | Content::Restored { .. } => {
                EncodeInput::new(self.ir(), self.fidelity())
            }
        }
    }

    pub(crate) fn fidelity(&self) -> Option<&SourceFidelity> {
        self.content.fidelity()
    }
}

impl Content {
    fn ir(&self) -> &CadIr {
        match self {
            Self::Neutral(ir) | Self::Read { ir, .. } | Self::Restored { ir, .. } => ir,
            Self::Decoded { result, .. } => result.ir(),
        }
    }

    pub(crate) fn fidelity(&self) -> Option<&SourceFidelity> {
        match self {
            Self::Neutral(_) => None,
            Self::Read { fidelity, .. } | Self::Restored { fidelity, .. } => Some(fidelity),
            Self::Decoded { result, .. } => Some(result.source_fidelity()),
        }
    }
}
