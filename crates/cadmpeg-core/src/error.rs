// SPDX-License-Identifier: Apache-2.0
//! Errors returned by codec parsing and resource enforcement.

pub(crate) mod resource;

use self::resource::{ResourceLimit, SourceLocation};
use crate::dialect::{DialectLayers, DuplicateDialectLayer};
use crate::target::TargetRefusal;

/// Errors a codec can raise.
///
/// Marked `#[non_exhaustive]`: external exhaustive matches must carry a
/// wildcard arm.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CodecError {
    /// The bytes are not this codec's format.
    #[error("not the expected format: {0}")]
    WrongFormat(String),
    /// The container was structurally malformed.
    #[error("malformed container: {0}")]
    Malformed(String),
    /// The document supplied to an encoder violates its input contract.
    #[error("invalid encoder input: {0}")]
    InvalidInput(String),
    /// A required read extended past the end of its window after commitment.
    ///
    /// Distinct from [`CodecError::Malformed`]: a truncation is missing input,
    /// not an inconsistency inside the bytes that are present.
    #[error(
        "truncated input during {} at space {} offset {}",
        .operation, .location.space.index(), .location.offset
    )]
    Truncated {
        /// Where the truncated read began.
        location: SourceLocation,
        /// Static operation that required the missing bytes.
        operation: &'static str,
    },
    /// A resource limit refused the decode: policy or the allocator.
    ///
    /// Never reported as [`CodecError::Malformed`]: a budget refusal is a
    /// statement about policy, not about the input.
    #[error(
        "resource limit on {:?}: {:?} (scope {:?}, limit {}, used {}, requested {})",
        .0.dimension, .0.reason, .0.scope, .0.limit, .0.used, .0.additional
    )]
    ResourceLimit(ResourceLimit),
    /// The document was identified, and its dialect is not supported.
    ///
    /// Never reported as [`CodecError::WrongFormat`]: the bytes are this
    /// codec's format, and the codec says so by carrying the identification it
    /// made. Identity survives refusal, so a caller can name what it was handed
    /// even though nothing was decoded.
    ///
    /// The SAT codec constructs this variant for a recognized stream kind that
    /// does not frame. The STEP codec constructs it for the Part 26 HDF5, Part
    /// 28 XML, and AP242 business-object XML encodings that it identifies but
    /// does not decode.
    ///
    /// The identification is boxed: it is the widest payload any variant of
    /// this enum carries, and every `Result<_, CodecError>` in the workspace
    /// would otherwise grow to its width.
    #[error("unsupported {} dialect {}: {message}", .dialects.primary().format(), .dialects.primary().dialect())]
    UnsupportedDialect {
        /// Every format layer identified before the refusal.
        dialects: Box<DialectLayers>,
        /// Why the identified dialect is not supported.
        message: String,
    },
    /// The encoder could not resolve or deliver a write target.
    #[error("{0}")]
    UnsupportedTarget(Box<TargetRefusal>),
    /// The codec does not implement a required capability.
    #[error("not implemented yet: {0}")]
    NotImplemented(String),
    /// Underlying I/O failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<ResourceLimit> for CodecError {
    fn from(limit: ResourceLimit) -> Self {
        Self::ResourceLimit(limit)
    }
}

impl CodecError {
    /// Builds a malformed-container error from a displayable message.
    pub fn malformed(message: impl std::fmt::Display) -> Self {
        Self::Malformed(message.to_string())
    }

    /// Whether the run failed and not the bytes: an I/O failure or a resource
    /// refusal. A reader that contains the errors of one part passes it on.
    pub const fn is_fatal(&self) -> bool {
        matches!(self, Self::Io(_) | Self::ResourceLimit(_))
    }

    /// Builds a truncation error at a qualified source location.
    pub const fn truncated(location: SourceLocation, operation: &'static str) -> Self {
        Self::Truncated {
            location,
            operation,
        }
    }
}

/// The value that `read` gives. `None` where the source is damaged. An error
/// that [stops the decode](CodecError::is_fatal) is no damage and stays one.
///
/// # Errors
///
/// Returns a fatal error of `read`.
pub fn readable<T>(read: Result<T, CodecError>) -> Result<Option<T>, CodecError> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_fatal() => Err(error),
        Err(_) => Ok(None),
    }
}

impl From<TargetRefusal> for CodecError {
    fn from(refusal: TargetRefusal) -> Self {
        Self::UnsupportedTarget(Box::new(refusal))
    }
}

/// A source property whose key names nothing, or whose key the record already
/// states, is an inconsistency inside the bytes that are present, so a reader
/// that refuses the whole property set reports it as a malformed container.
impl From<crate::text::NamedEntryError> for CodecError {
    fn from(refused: crate::text::NamedEntryError) -> Self {
        Self::malformed(refused)
    }
}

impl From<DuplicateDialectLayer> for CodecError {
    fn from(DuplicateDialectLayer(layer): DuplicateDialectLayer) -> Self {
        Self::malformed(format_args!("duplicate dialect layer key: {layer:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::{readable, CodecError};

    #[test]
    fn damage_reads_as_nothing_and_a_failed_read_stays_an_error() {
        assert_eq!(readable(Ok(7)).unwrap(), Some(7));
        let damaged = readable::<u32>(Err(CodecError::malformed("a wrong length")));
        assert_eq!(damaged.unwrap(), None);
        let failed = readable::<u32>(Err(CodecError::Io(std::io::Error::other("no device"))));
        assert!(matches!(failed, Err(CodecError::Io(_))));
    }
}
