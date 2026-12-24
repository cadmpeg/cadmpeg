// SPDX-License-Identifier: Apache-2.0
//! Fixture helpers for ASM and its codec consumers.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

pub mod carrier;
pub mod sab;

#[cfg(test)]
use crate::stream_error::{StreamError, StreamFailure};
#[cfg(test)]
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// Run a fixture with the service decode policy.
#[cfg(test)]
pub(crate) fn with_service_context<T>(
    bytes: &[u8],
    use_context: impl FnOnce(&DecodeContext<'_>) -> T,
) -> Result<T, cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())?;
    Ok(use_context(&ctx))
}

/// The result of a stream reader over a fixture, which must not fail on the
/// context or on a resource.
#[cfg(test)]
pub(crate) fn stream_outcome<T>(outcome: Result<T, StreamFailure>) -> Result<T, StreamError> {
    match outcome {
        Ok(value) => Ok(value),
        Err(
            StreamFailure::Parse(error)
            | StreamFailure::Malformed(error)
            | StreamFailure::NotImplemented(error),
        ) => Err(error),
        Err(StreamFailure::Operation(error)) => {
            panic!("test context operation failed: {error}")
        }
        Err(StreamFailure::Resource(error)) => {
            panic!(
                "test stream exhausted a resource: {}",
                StreamFailure::Resource(error)
            )
        }
    }
}

/// A degree-one `nubs` curve block with two poles.
#[cfg(test)]
pub(crate) fn curve_nubs_tokens() -> Vec<crate::sab::Token> {
    use crate::sab::Token;
    vec![
        Token::Ident("nubs".into()),
        Token::Long(1),
        Token::Enum(0),
        Token::Long(2),
        Token::Double(0.0),
        Token::Long(1),
        Token::Double(1.0),
        Token::Long(1),
        Token::Double(0.0),
        Token::Double(0.0),
        Token::Double(0.0),
        Token::Double(1.0),
        Token::Double(0.0),
        Token::Double(0.0),
    ]
}

/// The native token of a codec of format `test`.
#[cfg(test)]
pub(crate) fn native_token() -> cadmpeg_ir::native::NativeToken {
    use cadmpeg_core::decode::View;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::codec::{Codec, CodecBackend, Confidence, Decoded, FormatId};
    use cadmpeg_ir::native::NativeToken;

    struct TestCodec;

    impl CodecBackend for TestCodec {
        const FORMAT: FormatId = cadmpeg_ir::format_id!("test");

        fn detect_impl(
            &self,
            _ctx: &DecodeContext<'_>,
            _prefix: View<'_>,
        ) -> Result<Confidence, CodecError> {
            Ok(Confidence::No)
        }

        fn inspect_impl(
            &self,
            _ctx: &DecodeContext<'_>,
            _root: View<'_>,
        ) -> Result<cadmpeg_ir::ContainerSummary, CodecError> {
            panic!("the token codec does not inspect")
        }

        fn decode_impl(
            &self,
            _ctx: &DecodeContext<'_>,
            _token: NativeToken,
            _root: View<'_>,
        ) -> Result<Decoded, CodecError> {
            panic!("the token codec does not decode")
        }
    }

    TestCodec.native_token()
}
