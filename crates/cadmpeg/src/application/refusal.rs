// SPDX-License-Identifier: Apache-2.0
//! Typed conversion refusals.
//!
//! The command-report envelope serializes [`RefusalCode`] under `refusal.code`
//! with `status: "refused"` for a refusal that exits 1 and `status: "failed"`
//! for one that exits 2. [`ConversionRefusal::evidence`] is the one
//! projection every surface reads.

use std::borrow::Cow;
use std::fmt;
use std::path::Path;

use cadmpeg_core::decode::{DecodeDepth, ResourceFailure, ResourceLimit};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::target::TargetRefusal;
use cadmpeg_ir::codec::write::{StrictWriteRejection, WriterFailure};
use cadmpeg_ir::codec::DecodeFailure;
use cadmpeg_ir::report::strictness::code_name;
use cadmpeg_ir::report::{
    check::ValidationReport, decode::DecodeReport, export::ExportReport, loss::LossNote,
};
use serde::Serialize;

/// A conversion workflow either refuses a modeled request or fails
/// operationally.
#[derive(Debug)]
pub(crate) enum ApplicationError {
    /// A modeled conversion policy or capability refusal.
    Refusal(Box<ConversionRefusal>),
    /// A refusal after an input load completed.
    RefusalWithLoad {
        refusal: Box<ConversionRefusal>,
        load: Box<super::document::OwnedLoadReports>,
    },
    /// Filesystem, I/O, malformed implementation, or artifact failure.
    Operational(anyhow::Error),
}

impl ApplicationError {
    /// Returns the typed refusal when this is a modeled verdict.
    #[must_use]
    pub(crate) fn refusal(&self) -> Option<&ConversionRefusal> {
        match self {
            Self::Refusal(refusal) => Some(refusal.as_ref()),
            Self::RefusalWithLoad { refusal, .. } => Some(refusal.as_ref()),
            Self::Operational(_) => None,
        }
    }

    pub(crate) fn with_load(self, document: &super::document::LoadedDocument) -> Self {
        match self {
            Self::Refusal(refusal) => Self::RefusalWithLoad {
                refusal,
                load: Box::new(document.load_reports().into()),
            },
            other => other,
        }
    }

    pub(crate) fn load_reports(&self) -> Option<super::document::LoadReports<'_>> {
        match self {
            Self::RefusalWithLoad { load, .. } => Some(load.as_ref().as_ref()),
            _ => None,
        }
    }

    /// Preserve resource evidence while assigning the stage that requested it.
    #[must_use]
    pub(crate) fn at_stage(mut self, stage: RefusalStage) -> Self {
        if let Self::Refusal(ref mut refusal)
        | Self::RefusalWithLoad {
            ref mut refusal, ..
        } = self
        {
            if let ConversionRefusal::ResourceLimit { stage: current, .. } = refusal.as_mut() {
                *current = stage;
            }
        }
        self
    }

    /// Names the features an edit before a failed write affected.
    #[must_use]
    pub(crate) fn after_edit(mut self, features: &[String]) -> Self {
        if let Self::Refusal(ref mut refusal)
        | Self::RefusalWithLoad {
            ref mut refusal, ..
        } = self
        {
            if let ConversionRefusal::EncodeFailed {
                edited_features, ..
            } = refusal.as_mut()
            {
                *edited_features = Some(features.to_vec());
            }
        }
        self
    }

    /// Process exit status for this application result.
    #[must_use]
    pub(crate) fn exit_code(&self) -> u8 {
        self.refusal().map_or(2, ConversionRefusal::exit_code)
    }
}

impl From<ConversionRefusal> for ApplicationError {
    fn from(refusal: ConversionRefusal) -> Self {
        Self::Refusal(Box::new(refusal))
    }
}

impl From<anyhow::Error> for ApplicationError {
    fn from(error: anyhow::Error) -> Self {
        if let Some(cadmpeg_core::CodecError::ResourceLimit(limit)) =
            error.downcast_ref::<cadmpeg_core::CodecError>()
        {
            return cadmpeg_core::CodecError::ResourceLimit(*limit).into();
        }
        if let Some(cadmpeg_ir::codec::write::EncodeError::ResourceLimit(limit)) =
            error.downcast_ref::<cadmpeg_ir::codec::write::EncodeError>()
        {
            return cadmpeg_core::CodecError::ResourceLimit(*limit).into();
        }
        Self::Operational(error)
    }
}

impl From<std::io::Error> for ApplicationError {
    fn from(error: std::io::Error) -> Self {
        Self::Operational(error.into())
    }
}

impl From<cadmpeg_registry::RegistryLoadError> for ApplicationError {
    fn from(error: cadmpeg_registry::RegistryLoadError) -> Self {
        Self::Operational(error.into())
    }
}

impl From<serde_json::Error> for ApplicationError {
    fn from(error: serde_json::Error) -> Self {
        Self::Operational(error.into())
    }
}

impl From<cadmpeg_core::CodecError> for ApplicationError {
    fn from(error: cadmpeg_core::CodecError) -> Self {
        match error {
            cadmpeg_core::CodecError::ResourceLimit(limit) => ConversionRefusal::ResourceLimit {
                limit,
                stage: RefusalStage::Decode,
            }
            .into(),
            error => Self::Operational(error.into()),
        }
    }
}

impl From<cadmpeg_ir::codec::write::EncodeError> for ApplicationError {
    fn from(error: cadmpeg_ir::codec::write::EncodeError) -> Self {
        match error {
            cadmpeg_ir::codec::write::EncodeError::ResourceLimit(limit) => {
                ConversionRefusal::ResourceLimit {
                    limit,
                    stage: RefusalStage::Plan,
                }
                .into()
            }
            error => Self::Operational(error.into()),
        }
    }
}

impl fmt::Display for ApplicationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refusal(refusal) => fmt::Display::fmt(refusal.as_ref(), f),
            Self::RefusalWithLoad { refusal, .. } => fmt::Display::fmt(refusal.as_ref(), f),
            Self::Operational(error) if f.alternate() => write!(f, "{error:#}"),
            Self::Operational(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for ApplicationError {}

impl ApplicationError {
    /// Classifies a native codec's decode failure at the load site.
    ///
    /// I/O stays operational; a dialect the codec cannot admit and a strict
    /// floor keep their typed evidence; every other codec error is a decode
    /// refusal carrying the codec's message.
    #[must_use]
    pub(crate) fn from_decode_failure(
        path: &Path,
        format_id: cadmpeg_ir::codec::FormatId,
        failure: DecodeFailure,
    ) -> Self {
        match failure {
            DecodeFailure::StrictRejected { rejection } => {
                ConversionRefusal::StrictDecodeRejected { rejection }.into()
            }
            DecodeFailure::Codec(error) => {
                Self::from_codec_failure(path, format_id, "decoding", error)
            }
            failure => ConversionRefusal::DecodeFailed {
                message: format!(
                    "decode failed: decoding {} as {format_id}: {failure}",
                    path.display()
                ),
            }
            .into(),
        }
    }

    /// Classifies a codec failure while retaining the operation's input context.
    #[must_use]
    pub(crate) fn from_codec_failure(
        path: &Path,
        format_id: cadmpeg_ir::codec::FormatId,
        operation: &'static str,
        error: cadmpeg_core::CodecError,
    ) -> Self {
        match error {
            cadmpeg_core::CodecError::ResourceLimit(limit) => {
                cadmpeg_core::CodecError::ResourceLimit(limit).into()
            }
            cadmpeg_core::CodecError::Io(error) => Self::Operational(
                anyhow::Error::new(cadmpeg_core::CodecError::Io(error))
                    .context(format!("{operation} {} as {format_id}", path.display())),
            ),
            cadmpeg_core::CodecError::UnsupportedDialect { dialects, message } => {
                ConversionRefusal::unsupported_dialect(dialects, message).into()
            }
            error => ConversionRefusal::DecodeFailed {
                message: format!(
                    "decode failed: {operation} {} as {format_id}: {error}",
                    path.display()
                ),
            }
            .into(),
        }
    }
}

/// Stable refusal code written into command reports and used by tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefusalCode {
    /// A resource policy or allocator refused an operation.
    ResourceLimit,
    /// Native input decoding failed with a classified codec error.
    DecodeFailed,
    /// The input was identified but its dialect has no decode grammar.
    UnsupportedDialect,
    /// The decode's strictness refused a loss of its report.
    StrictDecodeRejected,
    /// `cadmpeg check` found errors.
    CheckFailed,
    /// The write's strictness refused a loss of the export report.
    StrictExportRejected,
    /// The measurement's strictness refused a loss of its report.
    StrictMeasureRejected,
    /// The measured state is not current.
    StaleStateRejected,
    /// The encoder cannot write the dialect `--to` named.
    UnsupportedTarget,
    /// The document records less of its source than measurement needs.
    InsufficientDepth,
    /// The selected format has no encoder in this build.
    UnsupportedOutputFormat,
    /// The writer failed while it planned the output.
    EncodeFailed,
    /// Binary container would stream to stdout without `--binary-stdout`.
    BinaryStdoutRejected,
    /// An edit helper refused the requested change.
    EditRejected,
    /// The target writes evaluated geometry and cannot persist a parameter edit.
    EditRequiresHistory,
    /// The target's construction history is not verified for cache-free edit reopen.
    EditTargetUnverified,
}

impl RefusalCode {
    /// Stable workflow metadata shared by every refusal carrying this code.
    const fn disposition(self) -> RefusalDisposition {
        let (stage, exit_code) = match self {
            Self::ResourceLimit | Self::DecodeFailed => (RefusalStage::Decode, 2),
            Self::UnsupportedDialect | Self::StrictDecodeRejected => (RefusalStage::Decode, 1),
            Self::CheckFailed => (RefusalStage::Check, 1),
            Self::StrictExportRejected => (RefusalStage::Export, 1),
            Self::StrictMeasureRejected | Self::StaleStateRejected => (RefusalStage::Measure, 1),
            Self::UnsupportedTarget | Self::InsufficientDepth | Self::UnsupportedOutputFormat => {
                (RefusalStage::Plan, 1)
            }
            Self::EncodeFailed | Self::BinaryStdoutRejected => (RefusalStage::Plan, 2),
            Self::EditRejected | Self::EditRequiresHistory | Self::EditTargetUnverified => {
                (RefusalStage::Edit, 1)
            }
        };
        RefusalDisposition { stage, exit_code }
    }
}

impl fmt::Display for RefusalCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ResourceLimit => "resource_limit",
            Self::DecodeFailed => "decode_failed",
            Self::UnsupportedDialect => "unsupported_dialect",
            Self::StrictDecodeRejected => "strict_decode_rejected",
            Self::CheckFailed => "check_failed",
            Self::StrictExportRejected => "strict_export_rejected",
            Self::StrictMeasureRejected => "strict_measure_rejected",
            Self::StaleStateRejected => "stale_state_rejected",
            Self::UnsupportedTarget => "unsupported_target",
            Self::InsufficientDepth => "insufficient_depth",
            Self::UnsupportedOutputFormat => "unsupported_output_format",
            Self::EncodeFailed => "encode_failed",
            Self::BinaryStdoutRejected => "binary_stdout_rejected",
            Self::EditRejected => "edit_rejected",
            Self::EditRequiresHistory => "edit_requires_history",
            Self::EditTargetUnverified => "edit_target_unverified",
        })
    }
}

impl Serialize for RefusalCode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Workflow stage that produced the refusal (`refusal.stage` on the wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefusalStage {
    /// Input resolved but conversion planning rejected the request.
    Plan,
    /// Input acquisition or decode refused.
    Decode,
    /// Validation refused.
    Check,
    /// Export loss policy or artifact emission refused.
    Export,
    /// Measurement of a loaded document refused.
    Measure,
    /// A parametric edit refused.
    Edit,
}

impl fmt::Display for RefusalStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Plan => "plan",
            Self::Decode => "decode",
            Self::Check => "check",
            Self::Export => "export",
            Self::Measure => "measure",
            Self::Edit => "edit",
        })
    }
}

impl Serialize for RefusalStage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Typed refusal from the conversion workflow.
///
/// Presentation messages, codes, typed detail, and retained reports are all
/// projected once by [`ConversionRefusal::evidence`].
#[derive(Debug)]
pub(crate) enum ConversionRefusal {
    /// An operation exhausted a policy budget or failed to allocate.
    ResourceLimit {
        /// Original resource evidence from the operation that refused.
        limit: ResourceLimit,
        /// Workflow stage that made the resource request.
        stage: RefusalStage,
    },
    /// Native input decoding failed before a document could be produced.
    DecodeFailed {
        /// Human-readable message.
        message: String,
    },
    /// Input identity was recovered before the codec refused its dialect.
    UnsupportedDialect {
        /// Every format layer identified before refusal.
        dialects: Box<DialectLayers>,
        /// Codec-owned reason no decode grammar can admit it.
        reason: String,
    },
    /// Decode completed, and the decode's strictness refused a loss in its
    /// report.
    StrictDecodeRejected {
        /// Completed decode report bound to the loss that caused refusal.
        rejection: cadmpeg_ir::codec::StrictDecodeRejection,
    },
    /// A CADIR read completed, but the caller's decode strictness refused an
    /// entry of its report.
    StrictReadRejected {
        /// The completed read report.
        report: DecodeReport,
        /// The index of the entry that refused the read.
        entry: usize,
    },
    /// `cadmpeg check` found errors.
    CheckFailed {
        /// Decode report available for an optional `--report`.
        decode_report: Option<DecodeReport>,
        /// Validation report available for an optional `--report`.
        validation: ValidationReport,
    },
    /// Export planning completed, and the write's strictness refused a loss
    /// in its report.
    StrictExportRejected {
        /// Decode report available for an optional `--report`.
        decode_report: Option<DecodeReport>,
        /// Validation report of a check that ran to its end.
        validation: Option<ValidationReport>,
        /// Completed export report bound to the loss that caused refusal.
        rejection: Box<StrictWriteRejection>,
    },
    /// The measurement completed, and its strictness refused a loss in its
    /// report.
    StrictMeasureRejected {
        /// Decode report available for an optional `--report`.
        decode_report: Option<DecodeReport>,
        /// The loss that caused refusal.
        loss: Box<LossNote>,
    },
    /// The selected state, or a current state under `--reject-stale`, is not
    /// current.
    StaleStateRejected {
        /// Human-readable message.
        message: String,
        /// Decode report available for an optional `--report`.
        decode_report: Option<DecodeReport>,
    },
    /// The command-line target cannot select a writable output format.
    UnsupportedOutputFormat {
        /// Human-readable selection failure.
        message: String,
    },
    /// The encoder could not resolve or deliver the requested target.
    UnsupportedTarget {
        /// Typed request state and the encoder's structured catalog.
        refusal: Box<TargetRefusal>,
        /// Decode report available for an optional `--report`.
        decode_report: Option<DecodeReport>,
        /// Validation report of a check that ran to its end.
        validation: Option<ValidationReport>,
    },
    /// The writer failed while it planned the output.
    EncodeFailed {
        /// The writer's failure.
        failure: WriterFailure,
        /// The features whose states an edit before the write invalidated,
        /// by name, when the document was edited.
        edited_features: Option<Vec<String>>,
        /// Decode report available for an optional `--report`.
        decode_report: Option<DecodeReport>,
        /// Validation report of a check that ran to its end.
        validation: Option<ValidationReport>,
    },
    /// Binary container would write to stdout without an override.
    BinaryStdoutRejected {
        /// Human-readable message.
        message: String,
    },
    /// The document records less of its source than measurement needs.
    InsufficientMeasureDepth {
        /// The input that records too little, where a command reads more than one.
        input: Option<String>,
        /// The depth measurement needs and the depth the document records.
        depth: DepthReport,
        /// Decode report available for an optional `--report`.
        decode_report: Option<DecodeReport>,
    },
    /// An edit helper refused the requested change.
    EditRejected {
        /// The edit helper's message.
        message: String,
    },
    /// `--set` on a target that writes evaluated geometry only.
    EditRequiresHistory {
        /// The target format, named as evaluated-geometry-only.
        message: String,
    },
    /// `--set` or `--config` on a target whose cache-free edit reopen is unverified.
    EditTargetUnverified {
        /// The fixed refusal message.
        message: String,
    },
}

/// Stable typed contents of the command-report `refusal` object.
#[derive(Debug, Serialize)]
pub(crate) struct RefusalReport<'a> {
    stage: RefusalStage,
    code: RefusalCode,
    message: Cow<'a, str>,
    #[serde(flatten)]
    detail: Option<RefusalDetail<'a>>,
}

/// Everything a surface may show or serialize about one refusal, projected
/// once from the variant.
#[derive(Debug)]
pub(crate) struct RefusalEvidence<'a> {
    /// Stable code for the report envelope and tests.
    code: RefusalCode,
    /// Presentation message for stderr and `refusal.message`.
    pub(super) message: Cow<'a, str>,
    /// Typed evidence the refusal carries beyond its message.
    detail: Option<RefusalDetail<'a>>,
    /// Reports completed before the refusal, for an optional `--report`.
    pub(crate) reports: RefusalReports<'a>,
}

/// Typed evidence serialized beside the refusal code.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum RefusalDetail<'a> {
    /// The resource request and the budget that refused it.
    Resource(ResourceReport),
    /// Every format layer identified before the codec refused.
    Dialects(&'a DialectLayers),
    /// The encoder's typed target refusal and catalog.
    Target(&'a TargetRefusal),
    /// The depth measurement needs and the depth the document records.
    Depth(DepthReport),
}

/// Depth evidence carried by an insufficient-depth refusal.
#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct DepthReport {
    /// The least depth the consumer needs.
    pub(crate) needed: DecodeDepth,
    /// The depth the document records.
    pub(crate) recorded: DecodeDepth,
}

/// Resource evidence carried by a command refusal.
#[derive(Debug, Serialize)]
struct ResourceReport {
    dimension: &'static str,
    reason: &'static str,
    limit: u64,
    used: u64,
    requested: u64,
    operation: &'static str,
}

impl From<&ResourceLimit> for ResourceReport {
    fn from(limit: &ResourceLimit) -> Self {
        let dimension = limit.dimension.as_str();
        let reason = match limit.reason {
            ResourceFailure::BudgetExceeded => "budget_exceeded",
            ResourceFailure::AllocationFailed => "allocation_failed",
        };
        Self {
            dimension,
            reason,
            limit: limit.limit,
            used: limit.used,
            requested: limit.additional,
            operation: limit.operation,
        }
    }
}

/// Reports a refusal retains from the stages that completed before it.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct RefusalReports<'a> {
    /// Completed decode report.
    pub(crate) decode: Option<&'a DecodeReport>,
    /// Completed validation report.
    pub(crate) check: Option<&'a ValidationReport>,
    /// Export report computed by encoder planning before rejection.
    pub(crate) export: Option<&'a ExportReport>,
}

/// Variant metadata that does not depend on a refusal's carried reports.
#[derive(Debug, Clone, Copy)]
struct RefusalDisposition {
    stage: RefusalStage,
    exit_code: u8,
}

impl ConversionRefusal {
    /// Constructs a decode refusal without duplicating ownership and wording at
    /// each surface that can inspect or load a native container.
    #[must_use]
    pub(crate) fn unsupported_dialect(
        dialects: Box<DialectLayers>,
        reason: impl Into<String>,
    ) -> Self {
        Self::UnsupportedDialect {
            dialects,
            reason: reason.into(),
        }
    }

    /// Projects code, message, typed detail, and retained reports at once.
    #[must_use]
    pub(crate) fn evidence(&self) -> RefusalEvidence<'_> {
        match self {
            Self::ResourceLimit { limit, .. } => RefusalEvidence {
                code: RefusalCode::ResourceLimit,
                message: Cow::Owned(format!(
                    "{} during {}",
                    cadmpeg_core::CodecError::ResourceLimit(*limit),
                    limit.operation
                )),
                detail: Some(RefusalDetail::Resource(limit.into())),
                reports: RefusalReports::default(),
            },
            Self::DecodeFailed { message } => RefusalEvidence {
                code: RefusalCode::DecodeFailed,
                message: Cow::Borrowed(message),
                detail: None,
                reports: RefusalReports::default(),
            },
            Self::UnsupportedDialect { dialects, reason } => RefusalEvidence {
                code: RefusalCode::UnsupportedDialect,
                message: Cow::Owned(unsupported_dialect_message(dialects, reason)),
                detail: Some(RefusalDetail::Dialects(dialects)),
                reports: RefusalReports::default(),
            },
            Self::StrictReadRejected { report, entry } => {
                let loss = &report.losses[*entry];
                RefusalEvidence {
                    code: RefusalCode::StrictDecodeRejected,
                    message: Cow::Owned(format!(
                        "the read's strictness refuses {}: {}",
                        code_name(&loss.code),
                        loss.message
                    )),
                    detail: None,
                    reports: RefusalReports {
                        decode: Some(report),
                        check: None,
                        export: None,
                    },
                }
            }
            Self::StrictDecodeRejected { rejection } => {
                let loss = rejection.loss();
                RefusalEvidence {
                    code: RefusalCode::StrictDecodeRejected,
                    message: Cow::Owned(format!(
                        "the decode's strictness refuses {}: {}",
                        code_name(&loss.code),
                        loss.message
                    )),
                    detail: None,
                    reports: RefusalReports {
                        decode: Some(rejection.report()),
                        check: None,
                        export: None,
                    },
                }
            }
            Self::CheckFailed {
                decode_report,
                validation,
            } => RefusalEvidence {
                code: RefusalCode::CheckFailed,
                message: Cow::Owned(format!("check found {} error(s)", validation.error_count())),
                detail: None,
                reports: RefusalReports {
                    decode: decode_report.as_ref(),
                    check: Some(validation),
                    export: None,
                },
            },
            Self::StrictExportRejected {
                decode_report,
                validation,
                rejection,
            } => {
                let loss = rejection.loss();
                RefusalEvidence {
                    code: RefusalCode::StrictExportRejected,
                    message: Cow::Owned(format!(
                        "the write's strictness refuses {}: {}",
                        code_name(&loss.code),
                        loss.message
                    )),
                    detail: None,
                    reports: RefusalReports {
                        decode: decode_report.as_ref(),
                        check: validation.as_ref(),
                        export: Some(rejection.report()),
                    },
                }
            }
            Self::StrictMeasureRejected {
                decode_report,
                loss,
            } => RefusalEvidence {
                code: RefusalCode::StrictMeasureRejected,
                message: Cow::Owned(format!(
                    "the measurement's strictness refuses {}: {}",
                    code_name(&loss.code),
                    loss.message
                )),
                detail: None,
                reports: RefusalReports {
                    decode: decode_report.as_ref(),
                    check: None,
                    export: None,
                },
            },
            Self::StaleStateRejected {
                message,
                decode_report,
            } => RefusalEvidence {
                code: RefusalCode::StaleStateRejected,
                message: Cow::Borrowed(message),
                detail: None,
                reports: RefusalReports {
                    decode: decode_report.as_ref(),
                    check: None,
                    export: None,
                },
            },
            Self::UnsupportedOutputFormat { message } => RefusalEvidence {
                code: RefusalCode::UnsupportedOutputFormat,
                message: Cow::Borrowed(message),
                detail: None,
                reports: RefusalReports::default(),
            },
            Self::UnsupportedTarget {
                refusal,
                decode_report,
                validation,
            } => RefusalEvidence {
                code: RefusalCode::UnsupportedTarget,
                message: Cow::Owned(refusal.to_string()),
                detail: Some(RefusalDetail::Target(refusal)),
                reports: RefusalReports {
                    decode: decode_report.as_ref(),
                    check: validation.as_ref(),
                    export: None,
                },
            },
            Self::EncodeFailed {
                failure,
                edited_features,
                decode_report,
                validation,
            } => RefusalEvidence {
                code: RefusalCode::EncodeFailed,
                message: Cow::Owned(match edited_features {
                    None => format!("encode failed: {failure}"),
                    Some(features) if features.is_empty() => {
                        format!("encode failed after the edit, which affects no feature: {failure}")
                    }
                    Some(features) => format!(
                        "encode failed after the edit, which affects the features {}: {failure}",
                        features.join(", ")
                    ),
                }),
                detail: None,
                reports: RefusalReports {
                    decode: decode_report.as_ref(),
                    check: validation.as_ref(),
                    export: None,
                },
            },
            Self::BinaryStdoutRejected { message } => RefusalEvidence {
                code: RefusalCode::BinaryStdoutRejected,
                message: Cow::Borrowed(message),
                detail: None,
                reports: RefusalReports::default(),
            },
            Self::InsufficientMeasureDepth {
                input,
                depth,
                decode_report,
            } => RefusalEvidence {
                code: RefusalCode::InsufficientDepth,
                message: Cow::Owned(format!(
                    "measurement needs a {}-depth decode, but {} records {} depth",
                    depth.needed,
                    input.as_deref().unwrap_or("the document"),
                    depth.recorded
                )),
                detail: Some(RefusalDetail::Depth(*depth)),
                reports: RefusalReports {
                    decode: decode_report.as_ref(),
                    check: None,
                    export: None,
                },
            },
            Self::EditRejected { message } => RefusalEvidence {
                code: RefusalCode::EditRejected,
                message: Cow::Borrowed(message),
                detail: None,
                reports: RefusalReports::default(),
            },
            Self::EditRequiresHistory { message } => RefusalEvidence {
                code: RefusalCode::EditRequiresHistory,
                message: Cow::Borrowed(message),
                detail: None,
                reports: RefusalReports::default(),
            },
            Self::EditTargetUnverified { message } => RefusalEvidence {
                code: RefusalCode::EditTargetUnverified,
                message: Cow::Borrowed(message),
                detail: None,
                reports: RefusalReports::default(),
            },
        }
    }

    /// Stable code for tests and the report envelope.
    #[must_use]
    pub(crate) fn code(&self) -> RefusalCode {
        self.evidence().code
    }

    /// Typed `refusal` object for a command report.
    #[must_use]
    pub(crate) fn report(&self) -> RefusalReport<'_> {
        let evidence = self.evidence();
        RefusalReport {
            stage: match self {
                Self::ResourceLimit { stage, .. } => *stage,
                _ => evidence.code.disposition().stage,
            },
            code: evidence.code,
            message: evidence.message,
            detail: evidence.detail,
        }
    }

    /// Process exit status for this refusal.
    ///
    /// Semantic model refusals exit 1. Resource, codec, and binary-stdout
    /// failures exit 2.
    #[must_use]
    pub(crate) fn exit_code(&self) -> u8 {
        self.code().disposition().exit_code
    }
}

fn unsupported_dialect_message(dialects: &DialectLayers, reason: &str) -> String {
    let primary = dialects.primary();
    let carried = dialects
        .iter()
        .skip(1)
        .map(|layer| layer.dialect().as_str())
        .collect::<Vec<_>>();
    if carried.is_empty() {
        format!(
            "unsupported {} dialect {}: {reason}",
            primary.format(),
            primary.dialect()
        )
    } else {
        format!(
            "unsupported {} dialect {}; carried layers: {}; {reason}",
            primary.format(),
            primary.dialect(),
            carried.join(", ")
        )
    }
}

impl fmt::Display for ConversionRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.evidence().message.as_ref())
    }
}

impl std::error::Error for ConversionRefusal {}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
    use cadmpeg_core::target::{TargetCatalog, TargetDescriptor};

    use super::{ApplicationError, ConversionRefusal, DepthReport, RefusalCode};
    use crate::application::transcoder::TargetSelection;
    use cadmpeg_core::target::TargetRefusal;
    use cadmpeg_ir::codec::DecodeFailure;
    use cadmpeg_ir::report::check::ValidationReport;

    const IGES_TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
        id: cadmpeg_core::dialect_id!("iges:5.3-fixed-ascii"),
        aliases: &[],
    }];
    const IGES_CATALOG: TargetCatalog = cadmpeg_core::target_catalog!(IGES_TARGETS, Some(0));

    fn report_value(refusal: &ConversionRefusal) -> serde_json::Value {
        json::to_value(refusal.report()).expect("serialize refusal report")
    }

    fn classify(failure: DecodeFailure) -> ApplicationError {
        ApplicationError::from_decode_failure(
            &PathBuf::from("part.step"),
            cadmpeg_ir::format_id!("step"),
            failure,
        )
    }

    #[test]
    fn refusal_codes_are_stable_for_tests_and_absent_from_display() {
        let refusal = ConversionRefusal::UnsupportedTarget {
            refusal: Box::new(TargetRefusal::unknown_explicit("iges:9.9", IGES_CATALOG)),
            decode_report: None,
            validation: Some(ValidationReport {
                coverage: cadmpeg_ir::report::check::ValidationCoverage::default(),
                entity_counts: BTreeMap::new(),
                findings: Vec::new(),
            }),
        };
        assert_eq!(refusal.code(), RefusalCode::UnsupportedTarget);
        assert_eq!(report_value(&refusal)["stage"], "plan");
        assert_eq!(refusal.exit_code(), 1);
        assert_eq!(
            refusal.to_string(),
            "iges cannot write iges:9.9: not a target this encoder can synthesize; available targets: iges:5.3-fixed-ascii"
        );
        let report = report_value(&refusal);
        assert_eq!(report["code"], "unsupported_target");
        assert_eq!(report["stage"], "plan");
        assert_eq!(report["target"]["refusal"]["kind"], "unknown_explicit");
        assert_eq!(report["target"]["format"], "iges");
        assert_eq!(report["target"]["refusal"]["requested"], "iges:9.9");
        assert_eq!(
            report["target"]["available"][0]["id"],
            "iges:5.3-fixed-ascii"
        );
    }

    #[test]
    fn a_measure_depth_refusal_reports_both_depths_at_plan() {
        let refusal = ConversionRefusal::InsufficientMeasureDepth {
            input: None,
            depth: DepthReport {
                needed: DecodeDepth::Geometry,
                recorded: DecodeDepth::Container,
            },
            decode_report: None,
        };
        assert_eq!(refusal.code(), RefusalCode::InsufficientDepth);
        assert_eq!(refusal.exit_code(), 1);
        assert_eq!(
            refusal.to_string(),
            "measurement needs a geometry-depth decode, but the document records container depth"
        );
        let report = report_value(&refusal);
        assert_eq!(report["code"], "insufficient_depth");
        assert_eq!(report["stage"], "plan");
        assert_eq!(report["depth"]["needed"], "geometry");
        assert_eq!(report["depth"]["recorded"], "container");
    }

    #[test]
    fn unsupported_decode_keeps_the_identification() {
        let matched = DialectMatch::refused(cadmpeg_core::dialect_id!("step:part-28-xml"));
        let refusal = ConversionRefusal::UnsupportedDialect {
            dialects: Box::new(DialectLayers::of(matched.clone())),
            reason: "the XML encoding has no decode grammar".into(),
        };

        let ConversionRefusal::UnsupportedDialect { dialects, .. } = &refusal else {
            panic!("the variant just constructed is preserved");
        };
        assert_eq!(dialects.primary(), &matched);
        assert_eq!(refusal.code(), RefusalCode::UnsupportedDialect);
        assert_eq!(report_value(&refusal)["stage"], "decode");
        assert_eq!(refusal.exit_code(), 1);
        assert_eq!(report_value(&refusal)["code"], "unsupported_dialect");
    }

    #[test]
    fn unsupported_decode_serializes_every_identified_layer() {
        let layers = DialectLayers::of(DialectMatch::refused(cadmpeg_core::dialect_id!(
            "sldprt:sw-2024"
        )))
        .with(DialectMatch::residual(cadmpeg_core::dialect_id!(
            "parasolid:unknown"
        )))
        .expect("distinct dialect layer keys");
        let refusal = ConversionRefusal::UnsupportedDialect {
            dialects: Box::new(layers),
            reason: "no decoder admits the host dialect".into(),
        };

        let report = report_value(&refusal);
        assert_eq!(report["dialects"]["primary"]["dialect"], "sldprt:sw-2024");
        assert_eq!(
            report["dialects"]["extra"][0]["dialect"],
            "parasolid:unknown"
        );
        assert!(refusal.to_string().contains("parasolid:unknown"));
    }

    #[test]
    fn unwritable_format_has_its_own_wire_code() {
        let refusal = ConversionRefusal::UnsupportedOutputFormat {
            message: "catia is not writable".into(),
        };

        assert_eq!(refusal.code(), RefusalCode::UnsupportedOutputFormat);
        assert_eq!(report_value(&refusal)["code"], "unsupported_output_format");
    }

    #[test]
    fn decode_classifier_preserves_an_unsupported_dialect_variant() {
        let matched = DialectMatch::refused(cadmpeg_core::dialect_id!("step:part-28-xml"));
        let classified = classify(DecodeFailure::Codec(
            cadmpeg_core::CodecError::UnsupportedDialect {
                dialects: Box::new(DialectLayers::of(matched.clone())),
                message: "the XML encoding has no decode grammar".into(),
            },
        ));
        let refusal = classified
            .refusal()
            .expect("codec refusal becomes an application refusal");

        let ConversionRefusal::UnsupportedDialect { dialects, .. } = refusal else {
            panic!("unsupported identity must not be flattened to DecodeFailed");
        };
        assert_eq!(dialects.primary(), &matched);
    }

    #[test]
    fn decode_classifier_keeps_io_operational() {
        let classified = classify(DecodeFailure::Codec(cadmpeg_core::CodecError::Io(
            std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "short read"),
        )));

        assert!(classified.refusal().is_none());
        assert_eq!(classified.exit_code(), 2);
        assert_eq!(classified.to_string(), "decoding part.step as step");
        assert!(format!("{classified:#}").contains("short read"));
    }

    #[test]
    fn binary_stdout_keeps_operational_exit_two() {
        let refusal = ConversionRefusal::BinaryStdoutRejected {
            message: "refusing to write binary sldprt to standard output".into(),
        };
        assert_eq!(refusal.code(), RefusalCode::BinaryStdoutRejected);
        assert_eq!(report_value(&refusal)["stage"], "plan");
        assert_eq!(refusal.exit_code(), 2);
    }

    #[test]
    fn decode_failure_is_a_structured_decode_refusal() {
        let refusal = ConversionRefusal::DecodeFailed {
            message: "decode failed: malformed container: test".into(),
        };
        assert_eq!(refusal.code(), RefusalCode::DecodeFailed);
        assert_eq!(report_value(&refusal)["stage"], "decode");
        assert_eq!(refusal.exit_code(), 2);
        let evidence = refusal.evidence();
        assert!(evidence.reports.decode.is_none());
        assert!(evidence.reports.check.is_none());
        assert!(evidence.detail.is_none());
        let report = report_value(&refusal);
        assert_eq!(report["code"], "decode_failed");
        assert_eq!(report["stage"], "decode");
    }

    #[test]
    fn check_refusal_maps_to_check_stage() {
        let refusal = ConversionRefusal::CheckFailed {
            decode_report: None,
            validation: ValidationReport {
                coverage: cadmpeg_ir::report::check::ValidationCoverage::default(),
                entity_counts: BTreeMap::new(),
                findings: Vec::new(),
            },
        };
        assert_eq!(report_value(&refusal)["stage"], "check");
        assert_eq!(refusal.code().to_string(), "check_failed");
    }

    #[test]
    fn a_measurement_strictness_refusal_maps_to_measure_stage() {
        let loss = cadmpeg_ir::codec::write::output_empty("message");
        let refusal = ConversionRefusal::StrictMeasureRejected {
            decode_report: None,
            loss: Box::new(loss),
        };
        assert_eq!(refusal.code(), RefusalCode::StrictMeasureRejected);
        assert_eq!(refusal.exit_code(), 1);
        let report = report_value(&refusal);
        assert_eq!(report["code"], "strict_measure_rejected");
        assert_eq!(report["stage"], "measure");
    }

    #[test]
    fn a_stale_state_refusal_maps_to_measure_stage() {
        let refusal = ConversionRefusal::StaleStateRejected {
            message: "the measured state cfg has status stale".to_owned(),
            decode_report: None,
        };
        assert_eq!(refusal.code(), RefusalCode::StaleStateRejected);
        assert_eq!(refusal.exit_code(), 1);
        assert_eq!(
            refusal.to_string(),
            "the measured state cfg has status stale"
        );
        let report = report_value(&refusal);
        assert_eq!(report["code"], "stale_state_rejected");
        assert_eq!(report["stage"], "measure");
    }

    #[test]
    fn an_unwritable_format_is_a_typed_plan_refusal() {
        let error = TargetSelection::resolve(Some("catia:v5"), None).unwrap_err();
        let refusal = error
            .refusal()
            .expect("unsupported output formats are semantic plan refusals");
        assert!(matches!(
            refusal,
            ConversionRefusal::UnsupportedOutputFormat { .. }
        ));
        assert_eq!(
            refusal.code(),
            crate::application::refusal::RefusalCode::UnsupportedOutputFormat
        );
        assert_eq!(json::to_value(refusal.report()).unwrap()["stage"], "plan");
        assert_eq!(refusal.exit_code(), 1);
    }

    #[test]
    fn resource_refusals_preserve_each_dimension_reason_and_request() {
        use cadmpeg_core::decode::{ResourceDimension, ResourceFailure, ResourceLimit};
        let dimensions = [
            (ResourceDimension::InputBytes, "input_bytes"),
            (ResourceDimension::DecompressedBytes, "decompressed_bytes"),
            (ResourceDimension::RetainedBytes, "retained_bytes"),
            (ResourceDimension::Entities, "entities"),
            (ResourceDimension::RecursionDepth, "recursion_depth"),
        ];
        for (dimension, name) in dimensions {
            for (reason, reason_name) in [
                (ResourceFailure::BudgetExceeded, "budget_exceeded"),
                (ResourceFailure::AllocationFailed, "allocation_failed"),
            ] {
                let limit = ResourceLimit::new(
                    dimension,
                    reason,
                    u64::MAX,
                    u64::MAX - 1,
                    2,
                    "synthetic resource request",
                );
                let error = classify(DecodeFailure::Codec(
                    cadmpeg_core::CodecError::ResourceLimit(limit),
                ));
                let refusal = error.refusal().expect("resources are reportable refusals");
                assert_eq!(error.exit_code(), 2);
                assert_eq!(refusal.code(), RefusalCode::ResourceLimit);
                let report = report_value(refusal);
                assert_eq!(report["stage"], "decode");
                assert_eq!(
                    report["resource"],
                    cadmpeg_core::json!({
                        "dimension": name, "reason": reason_name, "limit": u64::MAX,
                        "used": u64::MAX - 1, "requested": 2, "operation": limit.operation,
                    })
                );
                assert!(error
                    .to_string()
                    .contains("during synthetic resource request"));
            }
        }
    }

    #[test]
    fn contextual_resource_errors_retain_evidence_and_the_requesting_stage() {
        use cadmpeg_core::decode::{ResourceDimension, ResourceLimit};
        let limit = ResourceLimit::allocation_failed(
            ResourceDimension::RetainedBytes,
            8,
            4,
            "synthetic allocation",
        );
        for (stage, label) in [
            (super::RefusalStage::Check, "check"),
            (super::RefusalStage::Plan, "plan"),
            (super::RefusalStage::Export, "export"),
            (super::RefusalStage::Measure, "measure"),
        ] {
            let error = anyhow::Error::new(cadmpeg_core::CodecError::ResourceLimit(limit))
                .context("writing an artifact");
            let error = ApplicationError::from(error).at_stage(stage);
            assert_eq!(error.exit_code(), 2);
            let report = report_value(
                error
                    .refusal()
                    .expect("resource evidence survives anyhow context"),
            );
            assert_eq!(report["stage"], label);
            assert_eq!(report["code"], "resource_limit");
            assert_eq!(report["resource"]["reason"], "allocation_failed");
            assert_eq!(report["resource"]["limit"], 8);
            assert_eq!(report["resource"]["used"], 0);
            assert_eq!(report["resource"]["requested"], 4);
            assert_eq!(report["resource"]["operation"], "synthetic allocation");
        }
    }
}
