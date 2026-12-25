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
    let grammar = classification.grammar;
    let mut losses: Vec<_> = package
        .recovery_loss()
        .into_iter()
        .chain(package.duplicate_loss())
        .chain(classification.loss)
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
                    if parsed.encoding_assumed || parsed.removed_control_chars > 0 {
                        let mut parts = Vec::new();
                        if parsed.encoding_assumed {
                            parts.push(
                                "contains non-UTF-8 bytes without a stated code page; Latin-1 \
                                 decoding was assumed"
                                    .to_owned(),
                            );
                        }
                        if parsed.removed_control_chars > 0 {
                            parts.push(format!(
                                "had {} control characters stripped",
                                parsed.removed_control_chars
                            ));
                        }
                        losses.push(
                            EdrawingsLossCode::PropertyEncodingAssumed
                                .note(format!("application header text {}", parts.join(" and "))),
                        );
                    }
                    if parsed.tail_unverified {
                        let msg = if parsed.header.is_some() {
                            format!(
                                "application header revision {} tail layout failed validation; kept \
                                 writer, build, and revision only",
                                parsed.revision
                            )
                        } else {
                            format!(
                                "application header revision {} failed validation; header metadata \
                                 was dropped",
                                parsed.revision
                            )
                        };
                        losses.push(EdrawingsLossCode::StreamTrailingBytes.note(msg));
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
        DialectLayers::of(classification.matched),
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
    losses.extend(GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
    )?);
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

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::decode;
    use crate::loss::EdrawingsLossCode;
    use crate::test_support::assembly_package;

    fn push_pstr(out: &mut Vec<u8>, bytes: &[u8]) {
        out.push(u8::try_from(bytes.len()).unwrap());
        out.extend_from_slice(bytes);
    }

    fn header_stream(writer: &[u8]) -> Vec<u8> {
        let mut payload = vec![0xbe];
        push_pstr(&mut payload, writer);
        push_pstr(&mut payload, b"SWeModels-34.1");
        push_pstr(&mut payload, b"");
        push_pstr(&mut payload, b"");
        payload.push(0);
        payload.extend_from_slice(&[0_u8; 64]);
        payload.extend_from_slice(&51_u32.to_le_bytes());
        payload.push(1);
        payload.extend_from_slice(&[0_u8; 16]);
        push_pstr(&mut payload, b"");
        push_pstr(&mut payload, &[0x11_u8; 16]);
        push_pstr(&mut payload, &[0x22_u8; 16]);
        push_pstr(&mut payload, b"Config-0");
        payload.extend_from_slice(&[1, 0]);
        push_pstr(&mut payload, b"51;");
        payload.push(0);
        push_pstr(&mut payload, &[0x33_u8; 16]);
        payload.extend(std::iter::repeat_n(0_u8, 48));
        let declared = u32::try_from(payload.len()).unwrap();
        let mut out = vec![b'['];
        out.extend_from_slice(&declared.to_le_bytes());
        out.extend_from_slice(&payload);
        out.push(b']');
        out.push(b'z');
        out
    }

    fn decode_writer(writer: &[u8]) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        let package = assembly_package(&header_stream(writer));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, view) = DecodeContext::from_root_bytes(&package, &arena, &policy).unwrap();
        decode(&ctx, view).unwrap().body.losses
    }

    #[test]
    fn stripped_header_control_chars_report_as_property_encoding_note() {
        let ctrl_only = decode_writer(b"2026-\x07.00");
        assert!(
            !ctrl_only
                .iter()
                .any(|l| l.code == EdrawingsLossCode::StreamTrailingBytes.kind()),
            "unexpected stream.trailing-bytes note: {ctrl_only:?}"
        );
        let ctrl_notes: Vec<_> = ctrl_only
            .iter()
            .filter(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind())
            .collect();
        assert_eq!(ctrl_notes.len(), 1);
        assert!(ctrl_notes[0].message.contains("1 control characters"));

        let both = decode_writer(b"2026-\xe9\x07.00");
        assert!(!both
            .iter()
            .any(|l| l.code == EdrawingsLossCode::StreamTrailingBytes.kind()));
        let both_notes: Vec<_> = both
            .iter()
            .filter(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind())
            .collect();
        assert_eq!(both_notes.len(), 1);
        assert!(both_notes[0].message.contains("Latin-1"));
        assert!(both_notes[0].message.contains("1 control characters"));

        let clean = decode_writer(b"2026-01.00");
        assert!(!clean
            .iter()
            .any(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind()));
        assert!(!clean
            .iter()
            .any(|l| l.code == EdrawingsLossCode::StreamTrailingBytes.kind()));
    }

    #[test]
    fn bad_header_tail_and_prefix_fields_report_stream_trailing_bytes() {
        let build_with = |flag_0: u8, history: &[u8]| {
            let mut payload = vec![0xbe];
            push_pstr(&mut payload, b"2026-01.00");
            push_pstr(&mut payload, b"SWeModels-34.1");
            push_pstr(&mut payload, b"");
            push_pstr(&mut payload, b"");
            payload.push(flag_0);
            payload.extend_from_slice(&[0_u8; 64]);
            payload.extend_from_slice(&51_u32.to_le_bytes());
            payload.push(1);
            payload.extend_from_slice(&[0_u8; 16]);
            push_pstr(&mut payload, b"");
            push_pstr(&mut payload, &[0x11_u8; 16]);
            push_pstr(&mut payload, &[0x22_u8; 16]);
            push_pstr(&mut payload, b"Config-0");
            payload.extend_from_slice(&[1, 0]);
            push_pstr(&mut payload, history);
            payload.push(0);
            push_pstr(&mut payload, &[0x33_u8; 16]);
            payload.extend(std::iter::repeat_n(0_u8, 48));
            let declared = u32::try_from(payload.len()).unwrap();
            let mut out = vec![b'['];
            out.extend_from_slice(&declared.to_le_bytes());
            out.extend_from_slice(&payload);
            out.push(b']');
            out.push(b'z');
            out
        };

        let decode_one = |stream: &[u8]| {
            let package = assembly_package(stream);
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, view) = DecodeContext::from_root_bytes(&package, &arena, &policy).unwrap();
            decode(&ctx, view).unwrap()
        };

        let bad_tail = decode_one(&build_with(0, b"50;"));
        assert!(bad_tail
            .body
            .losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::StreamTrailingBytes.kind()
                && l.message.contains("kept writer, build, and revision only")));
        let attrs = &bad_tail.ir.source.as_ref().unwrap().attributes;
        assert_eq!(
            attrs
                .get(&cadmpeg_core::nonblank_const!("hsf_writer"))
                .map(String::as_str),
            Some("2026-01.00")
        );
        assert_eq!(
            attrs
                .get(&cadmpeg_core::nonblank_const!("hsf_build"))
                .map(String::as_str),
            Some("SWeModels-34.1")
        );
        assert_eq!(
            attrs
                .get(&cadmpeg_core::nonblank_const!("hsf_revision"))
                .map(String::as_str),
            Some("51")
        );

        let bad_prefix = decode_one(&build_with(2, b"51;"));
        assert!(bad_prefix
            .body
            .losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::StreamTrailingBytes.kind()
                && l.message.contains("header metadata was dropped")));
        assert!(!bad_prefix
            .ir
            .source
            .as_ref()
            .unwrap()
            .attributes
            .contains_key(&cadmpeg_core::nonblank_const!("hsf_writer")));
    }
}
