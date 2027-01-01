// SPDX-License-Identifier: Apache-2.0
//! Fixture helpers for ASM and its codec consumers.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

pub mod carrier;
pub mod sab;
pub mod tokens;

#[cfg(test)]
pub(crate) mod variable_blend;

#[cfg(test)]
use crate::brep::AsmBrep;
#[cfg(test)]
use crate::sab::{Record, Token};
#[cfg(test)]
use crate::stream_error::{StreamError, StreamFailure};
#[cfg(test)]
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
#[cfg(test)]
use cadmpeg_ir::Exactness;

#[cfg(test)]
pub(crate) fn with_service_context<T>(
    bytes: &[u8],
    use_context: impl FnOnce(&DecodeContext<'_>) -> T,
) -> Result<T, cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())?;
    Ok(use_context(&ctx))
}

/// Whether the annotations of `brep` give the record `id` a provenance, its
/// exactness, and whether they mark its geometry derived.
#[cfg(test)]
pub(crate) fn annotated_origin(brep: &AsmBrep, id: &str) -> (bool, Exactness, bool) {
    let mut annotations = cadmpeg_ir::annotations::AnnotationBuilder::new();
    crate::brep::annotations::annotate(&mut annotations, &brep.annotation_records, |stream| {
        cadmpeg_ir::StreamName::try_from(stream.to_owned()).expect("stream name")
    })
    .expect("the annotations are admitted");
    let annotations = annotations.build();
    let note = annotations.exactness().get(id);
    (
        annotations.provenance.contains_key(id),
        note.map_or(
            Exactness::ByteExact,
            cadmpeg_ir::annotations::ExactnessNote::entity,
        ),
        note.is_some_and(|note| note.fields().contains_key("geometry")),
    )
}

/// A quarter circle that the record states only as a parameter line on a
/// cylinder.
#[cfg(test)]
pub(crate) fn cacheless_par_int_cur_record(index: usize) -> Record {
    sab::record(
        index,
        "intcurve-curve",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::False,
            Token::SubtypeOpen,
            Token::Ident("par_int_cur".into()),
            Token::Long(22800),
            Token::Enum(2),
            Token::True,
            Token::Double(0.0),
            Token::True,
            Token::Double(std::f64::consts::FRAC_PI_2),
            Token::Enum(1),
            Token::Ident("cone".into()),
            Token::Position([0.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([1.0, 0.0, 0.0]),
            Token::Double(1.0),
            Token::False,
            Token::False,
            Token::Double(0.0),
            Token::Double(1.0),
            Token::Double(1.0),
            Token::False,
            Token::False,
            Token::False,
            Token::False,
            Token::False,
            Token::Ident("null_surface".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(0),
            Token::Long(2),
            Token::Double(0.0),
            Token::Long(1),
            Token::Double(std::f64::consts::FRAC_PI_2),
            Token::Long(1),
            Token::Double(2.0),
            Token::Double(0.0),
            Token::Double(2.0),
            Token::Double(std::f64::consts::FRAC_PI_2),
            Token::Ident("nullbs".into()),
            Token::False,
            Token::False,
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::True,
            Token::False,
            Token::SubtypeClose,
        ],
    )
}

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

#[cfg(test)]
pub(crate) fn native_token() -> cadmpeg_ir::native::NativeToken {
    use cadmpeg_core::decode::View;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::codec::{Codec, CodecBackend, Confidence, Decoded};
    use cadmpeg_ir::ids::FormatId;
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
