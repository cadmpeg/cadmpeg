// SPDX-License-Identifier: Apache-2.0
//! Reader refusal conversion.
use cadmpeg_core::{decode::ParseError, CodecError};

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    /// Bytes that break the bundle form.
    #[error("{0}")]
    Decode(String),
    /// An intact version 1 bundle that the reader does not decode, with the
    /// manifest's declared schema when the manifest was read.
    #[error("{message}")]
    Refused {
        message: String,
        schema: Option<String>,
    },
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
            Error::Refused { message, schema } => Self::UnsupportedDialect {
                dialects: Box::new(crate::dialect::refused(schema.as_deref())),
                message,
            },
            Error::Codec(error) => error,
        }
    }
}
