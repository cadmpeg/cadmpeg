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

#[derive(Debug)]
pub(crate) enum ApplicationError {
    Refusal(Box<ConversionRefusal>),
    RefusalWithLoad {
        refusal: Box<ConversionRefusal>,
        load: Box<super::document::OwnedLoadReports>,
    },
    Operational(anyhow::Error),
}

impl ApplicationError {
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

    fn refusal_mut(&mut self) -> Option<&mut ConversionRefusal> {
        match self {
            Self::Refusal(refusal) | Self::RefusalWithLoad { refusal, .. } => {
                Some(refusal.as_mut())
            }
            Self::Operational(_) => None,
        }
    }

    fn resource_limit(limit: ResourceLimit, stage: RefusalStage) -> Self {
        ConversionRefusal::ResourceLimit { limit, stage }.into()
    }

    #[must_use]
    pub(crate) fn at_stage(mut self, stage: RefusalStage) -> Self {
        if let Some(ConversionRefusal::ResourceLimit { stage: current, .. }) = self.refusal_mut() {
            *current = stage;
        }
        self
    }

    #[must_use]
    pub(crate) fn after_edit(mut self, features: &[String]) -> Self {
        if let Some(ConversionRefusal::EncodeFailed {
            edited_features, ..
        }) = self.refusal_mut()
        {
            *edited_features = Some(features.to_vec());
        }
        self
    }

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
            return Self::resource_limit(*limit, RefusalStage::Decode);
        }
        if let Some(cadmpeg_ir::codec::write::EncodeError::ResourceLimit(limit)) =
            error.downcast_ref::<cadmpeg_ir::codec::write::EncodeError>()
        {
            return Self::resource_limit(*limit, RefusalStage::Plan);
        }
        Self::Operational(error)
    }
}

/// The result of a decode session. A resource limit that the session holds
/// outranks every other failure of the work that it carried.
pub(crate) fn prefer_resource_limit<T>(
    result: anyhow::Result<T>,
    finished: Result<(), cadmpeg_core::CodecError>,
) -> anyhow::Result<T> {
    use cadmpeg_core::CodecError;

    let is_limit = |error: &anyhow::Error| {
        matches!(
            error.downcast_ref::<CodecError>(),
            Some(CodecError::ResourceLimit(_))
        )
    };
    match finished {
        Err(limit) if !result.as_ref().is_err_and(is_limit) => Err(limit.into()),
        _ => result,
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
            cadmpeg_core::CodecError::ResourceLimit(limit) => {
                Self::resource_limit(limit, RefusalStage::Decode)
            }
            error => Self::Operational(error.into()),
        }
    }
}

impl From<cadmpeg_ir::codec::write::EncodeError> for ApplicationError {
    fn from(error: cadmpeg_ir::codec::write::EncodeError) -> Self {
        match error {
            cadmpeg_ir::codec::write::EncodeError::ResourceLimit(limit) => {
                Self::resource_limit(limit, RefusalStage::Plan)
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
    #[must_use]
    pub(crate) fn from_decode_failure(
        path: &Path,
        format_id: cadmpeg_ir::ids::FormatId,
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

    #[must_use]
    pub(crate) fn from_detection_codec_failure(
        path: &Path,
        error: cadmpeg_core::CodecError,
    ) -> Self {
        match error {
            cadmpeg_core::CodecError::ResourceLimit(limit) => {
                Self::resource_limit(limit, RefusalStage::Decode)
            }
            cadmpeg_core::CodecError::Io(error) => Self::Operational(
                anyhow::Error::new(cadmpeg_core::CodecError::Io(error))
                    .context(format!("detecting {}", path.display())),
            ),
            cadmpeg_core::CodecError::UnsupportedDialect { dialects, message } => {
                ConversionRefusal::unsupported_dialect(dialects, message).into()
            }
            error => ConversionRefusal::DecodeFailed {
                message: format!("decode failed: detecting {}: {error}", path.display()),
            }
            .into(),
        }
    }

    #[must_use]
    pub(crate) fn from_codec_failure(
        path: &Path,
        format_id: cadmpeg_ir::ids::FormatId,
        operation: &'static str,
        error: cadmpeg_core::CodecError,
    ) -> Self {
        match error {
            cadmpeg_core::CodecError::ResourceLimit(limit) => {
                Self::resource_limit(limit, RefusalStage::Decode)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefusalCode {
    AmbiguousInput,
    UnregisteredInputFormat,
    UnrecognizedInput,
    UnsupportedInputFormat,
    ResourceLimit,
    DecodeFailed,
    UnsupportedDialect,
    StrictDecodeRejected,
    CheckFailed,
    StrictExportRejected,
    StrictMeasureRejected,
    StaleStateRejected,
    UnsupportedTarget,
    InsufficientDepth,
    UnsupportedOutputFormat,
    EncodeFailed,
    BinaryStdoutRejected,
    EditRejected,
    EditRequiresHistory,
    EditTargetUnverified,
}

impl RefusalCode {
    const fn disposition(self) -> RefusalDisposition {
        let (stage, exit_code) = match self {
            Self::AmbiguousInput
            | Self::UnregisteredInputFormat
            | Self::UnrecognizedInput
            | Self::UnsupportedInputFormat => (RefusalStage::Detect, 2),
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
            Self::AmbiguousInput => "ambiguous_input",
            Self::UnregisteredInputFormat => "unregistered_input_format",
            Self::UnrecognizedInput => "unrecognized_input",
            Self::UnsupportedInputFormat => "unsupported_input_format",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefusalStage {
    Detect,
    Plan,
    Decode,
    Check,
    Export,
    Measure,
    Edit,
}

impl fmt::Display for RefusalStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Detect => "detect",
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

#[derive(Debug)]
pub(crate) enum ConversionRefusal {
    AmbiguousInput {
        confidence: cadmpeg_ir::codec::Confidence,
        candidates: Vec<cadmpeg_ir::ids::FormatId>,
        message: String,
    },
    UnregisteredInputFormat {
        format: cadmpeg_ir::ids::FormatId,
        message: String,
    },
    UnrecognizedInput {
        message: String,
    },
    UnsupportedInputFormat {
        format: cadmpeg_ir::ids::FormatId,
        message: String,
    },
    ResourceLimit {
        limit: ResourceLimit,
        stage: RefusalStage,
    },
    DecodeFailed {
        message: String,
    },
    UnsupportedDialect {
        dialects: Box<DialectLayers>,
        reason: String,
    },
    StrictDecodeRejected {
        rejection: cadmpeg_ir::codec::StrictDecodeRejection,
    },
    StrictReadRejected {
        report: DecodeReport,
        entry: usize,
    },
    CheckFailed {
        decode_report: Option<DecodeReport>,
        validation: ValidationReport,
    },
    StrictExportRejected {
        decode_report: Option<DecodeReport>,
        validation: Option<ValidationReport>,
        rejection: Box<StrictWriteRejection>,
    },
    StrictMeasureRejected {
        decode_report: Option<DecodeReport>,
        /// What the loss is of: a measurement or a simulation.
        operation: &'static str,
        loss: Box<LossNote>,
    },
    StaleStateRejected {
        message: String,
        decode_report: Option<DecodeReport>,
    },
    UnsupportedOutputFormat {
        message: String,
    },
    UnsupportedTarget {
        refusal: Box<TargetRefusal>,
        decode_report: Option<DecodeReport>,
        validation: Option<ValidationReport>,
    },
    EncodeFailed {
        failure: WriterFailure,
        edited_features: Option<Vec<String>>,
        decode_report: Option<DecodeReport>,
        validation: Option<ValidationReport>,
    },
    BinaryStdoutRejected {
        message: String,
    },
    InsufficientMeasureDepth {
        input: Option<String>,
        depth: DepthReport,
        decode_report: Option<DecodeReport>,
    },
    EditRejected {
        message: String,
    },
    EditRequiresHistory {
        message: String,
    },
    EditTargetUnverified {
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

#[derive(Debug)]
pub(crate) struct RefusalEvidence<'a> {
    code: RefusalCode,
    pub(crate) message: Cow<'a, str>,
    detail: Option<RefusalDetail<'a>>,
    pub(crate) reports: RefusalReports<'a>,
}

/// Typed evidence serialized beside the refusal code.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum RefusalDetail<'a> {
    /// The confidence and candidate format ids of an ambiguous detection.
    Detection(DetectionReport),
    /// The format id named by an unregistered or unsupported input refusal.
    Format(&'static str),
    /// The resource request and the budget that refused it.
    Resource(ResourceReport),
    /// Every format layer identified before the codec refused.
    Dialects(&'a DialectLayers),
    /// The encoder's typed target refusal and catalog.
    Target(&'a TargetRefusal),
    /// The depth measurement needs and the depth the document records.
    Depth(DepthReport),
}

/// Detection tie evidence carried by an ambiguous-input refusal.
#[derive(Debug, Serialize)]
struct DetectionReport {
    confidence: cadmpeg_ir::codec::Confidence,
    candidates: Vec<&'static str>,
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

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct RefusalReports<'a> {
    pub(crate) decode: Option<&'a DecodeReport>,
    pub(crate) check: Option<&'a ValidationReport>,
    pub(crate) export: Option<&'a ExportReport>,
}

#[derive(Debug, Clone, Copy)]
struct RefusalDisposition {
    stage: RefusalStage,
    exit_code: u8,
}

impl ConversionRefusal {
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

    #[must_use]
    pub(crate) fn evidence(&self) -> RefusalEvidence<'_> {
        match self {
            Self::AmbiguousInput {
                confidence,
                candidates,
                message,
            } => RefusalEvidence {
                code: RefusalCode::AmbiguousInput,
                message: Cow::Borrowed(message),
                detail: Some(RefusalDetail::Detection(DetectionReport {
                    confidence: *confidence,
                    candidates: candidates
                        .iter()
                        .copied()
                        .map(cadmpeg_ir::ids::FormatId::as_str)
                        .collect(),
                })),
                reports: RefusalReports::default(),
            },
            Self::UnregisteredInputFormat { format, message } => RefusalEvidence {
                code: RefusalCode::UnregisteredInputFormat,
                message: Cow::Borrowed(message),
                detail: Some(RefusalDetail::Format(format.as_str())),
                reports: RefusalReports::default(),
            },
            Self::UnrecognizedInput { message } => RefusalEvidence {
                code: RefusalCode::UnrecognizedInput,
                message: Cow::Borrowed(message),
                detail: None,
                reports: RefusalReports::default(),
            },
            Self::UnsupportedInputFormat { format, message } => RefusalEvidence {
                code: RefusalCode::UnsupportedInputFormat,
                message: Cow::Borrowed(message),
                detail: Some(RefusalDetail::Format(format.as_str())),
                reports: RefusalReports::default(),
            },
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
            Self::StrictReadRejected { report, entry } => strictness_evidence(
                RefusalCode::StrictDecodeRejected,
                "read",
                &report.losses[*entry],
                RefusalReports {
                    decode: Some(report),
                    ..RefusalReports::default()
                },
            ),
            Self::StrictDecodeRejected { rejection } => strictness_evidence(
                RefusalCode::StrictDecodeRejected,
                "decode",
                rejection.loss(),
                RefusalReports {
                    decode: Some(rejection.report()),
                    ..RefusalReports::default()
                },
            ),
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
            } => strictness_evidence(
                RefusalCode::StrictExportRejected,
                "write",
                rejection.loss(),
                RefusalReports {
                    decode: decode_report.as_ref(),
                    check: validation.as_ref(),
                    export: Some(rejection.report()),
                },
            ),
            Self::StrictMeasureRejected {
                decode_report,
                operation,
                loss,
            } => strictness_evidence(
                RefusalCode::StrictMeasureRejected,
                operation,
                loss,
                RefusalReports {
                    decode: decode_report.as_ref(),
                    ..RefusalReports::default()
                },
            ),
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

    #[must_use]
    pub(crate) fn code(&self) -> RefusalCode {
        self.evidence().code
    }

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

    #[must_use]
    pub(crate) fn exit_code(&self) -> u8 {
        self.code().disposition().exit_code
    }
}

fn strictness_evidence<'a>(
    code: RefusalCode,
    stage: &str,
    loss: &'a LossNote,
    reports: RefusalReports<'a>,
) -> RefusalEvidence<'a> {
    RefusalEvidence {
        code,
        message: Cow::Owned(format!(
            "the {stage}'s strictness refuses {}: {}",
            code_name(&loss.code),
            loss.message
        )),
        detail: None,
        reports,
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
    use std::path::PathBuf;

    use cadmpeg_core::dialect::{DialectLayers, DialectMatch};

    use super::{ApplicationError, ConversionRefusal, RefusalCode};
    use cadmpeg_ir::codec::DecodeFailure;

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
    fn detection_codec_classifier_maps_malformed_and_keeps_io_operational() {
        let malformed = ApplicationError::from_detection_codec_failure(
            &PathBuf::from("part.bin"),
            cadmpeg_core::CodecError::malformed("bad header"),
        );
        assert_eq!(malformed.exit_code(), 2);
        let report = report_value(malformed.refusal().expect("typed decode_failed refusal"));
        assert_eq!(report["stage"], "decode");
        assert_eq!(report["code"], "decode_failed");

        let io_err = ApplicationError::from_detection_codec_failure(
            &PathBuf::from("part.bin"),
            cadmpeg_core::CodecError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "short read",
            )),
        );
        assert!(io_err.refusal().is_none());
        assert_eq!(io_err.exit_code(), 2);
        assert_eq!(io_err.to_string(), "detecting part.bin");

        let limit = cadmpeg_core::decode::ResourceLimit::new(
            cadmpeg_core::decode::ResourceDimension::InputBytes,
            cadmpeg_core::decode::ResourceFailure::BudgetExceeded,
            4,
            4,
            1,
            "complete input",
        );
        let resource = ApplicationError::from_detection_codec_failure(
            &PathBuf::from("part.bin"),
            cadmpeg_core::CodecError::ResourceLimit(limit),
        );
        assert_eq!(resource.exit_code(), 2);
        let report = report_value(resource.refusal().expect("typed resource_limit refusal"));
        assert_eq!(report["stage"], "decode");
        assert_eq!(report["code"], "resource_limit");
    }

    #[test]
    fn a_session_limit_outranks_every_other_failure() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
        use cadmpeg_core::CodecError;

        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::default();
        policy.limits.max_entities = 0;
        let finished = || {
            let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
            assert!(matches!(
                ctx.charge_entities(1, "test"),
                Err(CodecError::ResourceLimit(_))
            ));
            ctx.finish_session()
        };
        let is_limit = |error: &anyhow::Error| {
            matches!(
                error.downcast_ref::<CodecError>(),
                Some(CodecError::ResourceLimit(_))
            )
        };
        let other = || Err::<(), _>(anyhow::anyhow!("other"));
        let limit = super::prefer_resource_limit(other(), finished()).unwrap_err();
        assert!(is_limit(&limit), "{limit:#}");
        assert!(is_limit(
            &super::prefer_resource_limit(Ok(()), finished()).unwrap_err()
        ));
        let named = finished().map_err(|error| anyhow::Error::from(error).context("member"));
        let named = super::prefer_resource_limit(named, finished()).unwrap_err();
        assert!(is_limit(&named));
        assert_eq!(named.to_string(), "member");
        let kept = super::prefer_resource_limit(other(), Ok(())).unwrap_err();
        assert_eq!(kept.to_string(), "other");
        super::prefer_resource_limit(Ok(()), Ok(())).unwrap();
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
