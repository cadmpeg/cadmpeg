// SPDX-License-Identifier: Apache-2.0
//! Reader refusal conversion.
use cadmpeg_core::{decode::ParseError, CodecError};

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    /// Bytes that break the bundle form.
    #[error("{0}")]
    Decode(String),
    /// An intact version 1 bundle that the reader does not decode.
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Codec(#[from] CodecError),
}
impl From<ParseError> for Error {
    fn from(value: ParseError) -> Self {
        Self::Codec(value.into())
    }
}
impl From<Error> for CodecError {
    fn from(value: Error) -> Self {
        match value {
            Error::Decode(message) => Self::malformed(message),
            Error::Refused(message) => Self::UnsupportedDialect {
                dialects: Box::new(crate::dialect::layers(None)),
                message,
            },
            Error::Codec(error) => error,
        }
    }
}
