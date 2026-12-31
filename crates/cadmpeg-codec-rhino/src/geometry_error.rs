// SPDX-License-Identifier: Apache-2.0
//! The refusal of a geometry record.

use cadmpeg_core::CodecError;

use crate::chunks::FramingError;
use crate::loss::PartError;

#[derive(Debug)]
pub(crate) enum GeometryError {
    UnsupportedVersion { offset: usize, message: String },
    Malformed(FramingError),
    Codec(CodecError),
}

impl GeometryError {
    pub(crate) fn malformed(offset: usize, message: impl Into<String>) -> Self {
        Self::Malformed(FramingError::structural(offset, message))
    }

    pub(crate) fn allocation_refused(offset: usize, what: &str, error: &CodecError) -> Self {
        match error {
            CodecError::ResourceLimit(limit) => Self::Codec(CodecError::ResourceLimit(*limit)),
            _ => Self::malformed(offset, format!("{what} allocation refused: {error}")),
        }
    }

    pub(crate) fn unpositioned(message: impl Into<String>) -> Self {
        Self::Malformed(FramingError::unpositioned(message))
    }

    pub(crate) fn undecoded(offset: usize, message: impl Into<String>) -> Self {
        Self::Malformed(FramingError::unsupported(offset, message))
    }

    pub(crate) fn unsupported(offset: usize, message: impl Into<String>) -> Self {
        Self::UnsupportedVersion {
            offset,
            message: message.into(),
        }
    }

    pub(crate) fn unless_limit(self) -> Result<Self, CodecError> {
        match self {
            Self::Codec(error @ CodecError::ResourceLimit(_)) => Err(error),
            other => Ok(other),
        }
    }

    pub(crate) const fn cause(&self) -> cadmpeg_ir::unknown::part::Cause {
        match self {
            Self::UnsupportedVersion { .. } => cadmpeg_ir::unknown::part::Cause::Undecoded,
            Self::Malformed(error) => error.cause(),
            Self::Codec(error) => cadmpeg_ir::unknown::part::Cause::Unreadable.of(error),
        }
    }
}

impl PartError for GeometryError {
    fn is_limit(&self) -> bool {
        matches!(self, Self::Codec(error) if error.is_limit())
    }
}

impl std::fmt::Display for GeometryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedVersion { offset, message } => {
                write!(formatter, "unsupported version at {offset}: {message}")
            }
            Self::Malformed(error) => error.fmt(formatter),
            Self::Codec(error) => error.fmt(formatter),
        }
    }
}

impl From<CodecError> for GeometryError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

impl From<FramingError> for GeometryError {
    fn from(error: FramingError) -> Self {
        match error {
            FramingError::Resource(limit) => Self::Codec(CodecError::ResourceLimit(limit)),
            other => Self::Malformed(other),
        }
    }
}

impl From<cadmpeg_core::decode::ParseError> for GeometryError {
    fn from(error: cadmpeg_core::decode::ParseError) -> Self {
        use cadmpeg_core::decode::ParseErrorKind;
        let Ok(offset) = usize::try_from(error.location.offset) else {
            return Self::Codec(CodecError::NotImplemented(
                "Rhino parse error offset exceeds address space".to_owned(),
            ));
        };
        match error.kind {
            ParseErrorKind::UnexpectedEof { needed, .. } => {
                Self::Malformed(FramingError::Truncated {
                    offset,
                    needed: match usize::try_from(needed) {
                        Ok(needed) => needed,
                        Err(_) => {
                            return Self::Codec(CodecError::NotImplemented(
                                "Rhino parse error length exceeds address space".to_owned(),
                            ))
                        }
                    },
                })
            }
            ParseErrorKind::InvalidValue => Self::Malformed(FramingError::Structural {
                offset,
                message: format!("invalid value during {}", error.operation),
            }),
            ParseErrorKind::InvalidFraming => Self::Malformed(FramingError::Structural {
                offset,
                message: format!("invalid framing during {}", error.operation),
            }),
        }
    }
}

pub(crate) fn error(offset: usize, message: impl Into<String>) -> GeometryError {
    GeometryError::malformed(offset, message)
}
