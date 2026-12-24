// SPDX-License-Identifier: Apache-2.0
//! Package decode.
//!
//! Decode opens the package, classifies it from the `eModel` comment line,
//! and expands the model stream. [`crate::hsf`] walks the stream and emits the
//! bodies, definitions, and occurrences.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::SourceFidelity;

use crate::loss::EdrawingsLossCode;
use crate::package::Package;
use crate::stream;

/// Source attribute counting the archive members.
const ATTRIBUTE_MEMBERS: &str = "member_count";
/// Source attribute naming the model stream version.
const ATTRIBUTE_HSF_VERSION: &str = "hsf_version";
/// Source attribute naming the writer release from the application header block.
const ATTRIBUTE_HSF_WRITER: &str = "hsf_writer";
/// Source attribute naming the writer build from the application header block.
const ATTRIBUTE_HSF_BUILD: &str = "hsf_build";
/// Source attribute naming the integer revision from the application header block.
const ATTRIBUTE_HSF_REVISION: &str = "hsf_revision";
/// Source attribute counting the bytes of the inflated model stream.
const ATTRIBUTE_BODY_BYTES: &str = "model_stream_bytes";

pub(crate) fn decode<'a>(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Decoded, CodecError> {
    let package = Package::open(ctx, root)?;
    let member = package.model(ctx)?;
    let wrapper = stream::read_wrapper(member)?;
    let classification = crate::dialect::classify(Some(&wrapper.version));
    let grammar = classification.grammar();
    let mut losses: Vec<_> = package
        .recovery_loss()
        .into_iter()
        .chain(package.duplicate_loss())
        .chain(classification.loss())
        .collect();
    let mut attributes = BTreeMap::from([
        (
            cadmpeg_core::nonblank_const!(ATTRIBUTE_MEMBERS),
            package.member_count().to_string(),
        ),
        (
            cadmpeg_core::nonblank_const!(ATTRIBUTE_HSF_VERSION),
            wrapper.version.text().to_owned(),
        ),
    ]);
    let mut model_body = None;
    let mut parsed_header = None;
    let mut given_up = Vec::new();
    if !ctx.container_only() {
        match stream::parse_with_wrapper(ctx, member, &wrapper) {
            Ok(model) => {
                if !model.tail_is_observed() {
                    losses.push(EdrawingsLossCode::StreamTrailingBytes.note(format!(
                        "{} bytes follow the {} byte zlib stream and were not transferred",
                        model.tail.len(),
                        model.compressed_len
                    )));
                }
                attributes.insert(
                    cadmpeg_core::nonblank_const!(ATTRIBUTE_BODY_BYTES),
                    model.body.window().len().to_string(),
                );
                if let Ok(parsed) = crate::header::parse(model.body) {
                    if parsed.encoding_assumed {
                        losses.push(EdrawingsLossCode::PropertyEncodingAssumed.note(
                            "application header text contains non-UTF-8 bytes without a stated \
                             code page; Latin-1 decoding was assumed",
                        ));
                    }
                    if parsed.removed_control_chars > 0 {
                        losses.push(EdrawingsLossCode::StreamTrailingBytes.note(format!(
                            "{} control characters were stripped from application header text",
                            parsed.removed_control_chars
                        )));
                    }
                    if parsed.tail_unverified {
                        losses.push(EdrawingsLossCode::StreamTrailingBytes.note(format!(
                            "application header revision {} tail layout failed validation; kept \
                             writer, build, and revision only",
                            parsed.revision
                        )));
                    }
                    if let Some(header) = parsed.header {
                        if let Some(writer) = &header.writer {
                            attributes.insert(
                                cadmpeg_core::nonblank_const!(ATTRIBUTE_HSF_WRITER),
                                writer.clone(),
                            );
                        }
                        if let Some(build) = &header.build {
                            attributes.insert(
                                cadmpeg_core::nonblank_const!(ATTRIBUTE_HSF_BUILD),
                                build.clone(),
                            );
                        }
                        attributes.insert(
                            cadmpeg_core::nonblank_const!(ATTRIBUTE_HSF_REVISION),
                            header.revision.to_string(),
                        );
                        parsed_header = Some(header);
                    }
                }
                model_body = Some(model.body);
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => given_up.push(give_up_model(
                ctx,
                &package,
                Cause::Unreadable.of(&error),
                CodecError::malformed(format_args!(
                    "the eModel model stream did not open: {error}"
                )),
            )?),
        }
    }
    let mut ir = CadIr::decoded(SourceMeta::classified(
        DialectLayers::of(classification.into_matched()),
        attributes,
    ));
    let mut geometry_transferred = false;
    if let Some(body) = model_body {
        let materials_xml = package.materials(ctx)?;
        match crate::hsf::decode_body(
            ctx,
            crate::hsf::ModelInput {
                body,
                materials_xml,
                parsed_header: parsed_header.as_ref(),
                grammar,
            },
            &mut ir,
            &mut losses,
            &mut given_up,
        )? {
            Ok(transferred) => geometry_transferred = transferred,
            Err((cause, error)) => given_up.push(give_up_model(ctx, &package, cause, error)?),
        }
    }
    if !ctx.container_only() {
        if let Some(archive) = package.archive() {
            crate::hsf::apply_package_extras(ctx, archive, &mut ir, &mut losses)?;
        }
    }
    let mut source_fidelity = SourceFidelity::for_root(root);
    for part in given_up {
        losses.push(part.commit(ctx, &mut ir, &mut source_fidelity)?);
    }
    Ok(Decoded {
        ir,
        body: {
            let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry_transferred));
            body.losses = losses;
            body
        },
        source_fidelity,
    })
}

/// Gives up the `eModel` archive entry, keeping its stored bytes.
fn give_up_model(
    ctx: &DecodeContext<'_>,
    package: &Package<'_>,
    cause: Cause,
    error: CodecError,
) -> Result<GivenUpPart, CodecError> {
    let part = Part::new(
        "edrawings",
        "archive-entry",
        package.stored_model()?,
        [ArenaClass::Model],
    )
    .named(crate::package::MODEL_MEMBER);
    ctx.give_up_part(part, cause, error)
}
