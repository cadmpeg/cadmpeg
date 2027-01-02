// SPDX-License-Identifier: Apache-2.0
//! Package decode.
//!
//! Decode opens the package, classifies it from the `eModel` comment line,
//! and expands the model stream. [`crate::hsf`] walks the stream and emits the
//! bodies, definitions, and occurrences.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::SourceFidelity;
use cadmpeg_ir::SourceMeta;

use crate::loss::EdrawingsLossCode;
use crate::package::Package;
use crate::stream;

const ATTRIBUTE_MEMBERS: &str = "member_count";
const ATTRIBUTE_HSF_VERSION: &str = "hsf_version";
const ATTRIBUTE_HSF_WRITER: &str = "hsf_writer";
const ATTRIBUTE_HSF_BUILD: &str = "hsf_build";
const ATTRIBUTE_HSF_REVISION: &str = "hsf_revision";
const ATTRIBUTE_OLE_RELEASE_YEAR: &str = "ole_release_year";
const ATTRIBUTE_BODY_BYTES: &str = "model_stream_bytes";
const OLE_MEMBER_LEN: usize = 12;
const OLE_YEAR_BASE: u32 = 2007;
const OLE_YEAR_STRIDE: u32 = 1000;

fn parse_ole_release_year(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != OLE_MEMBER_LEN || bytes.get(4..OLE_MEMBER_LEN) != Some(&[0_u8; 8]) {
        return None;
    }
    let raw = View::u32_le_at(bytes, 0)?;
    if raw == 0 || raw.checked_rem(OLE_YEAR_STRIDE) != Some(0) {
        return None;
    }
    OLE_YEAR_BASE.checked_add(raw.checked_div(OLE_YEAR_STRIDE)?)
}

pub(crate) fn decode<'a>(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Decoded, CodecError> {
    let package = Package::open(ctx, root)?;
    let member = package.model(ctx)?;
    let version = stream::declared_version(member);
    let classification = crate::dialect::classify(version.as_ref());
    let grammar = classification.grammar;
    let mut losses = package.losses(classification.loss);
    let mut attributes = BTreeMap::from([(
        cadmpeg_core::nonblank_const!(ATTRIBUTE_MEMBERS),
        package.member_count().to_string(),
    )]);
    if let Some(version) = &version {
        attributes.insert(
            cadmpeg_core::nonblank_const!(ATTRIBUTE_HSF_VERSION),
            version.text().to_owned(),
        );
    }
    if !ctx.container_only() {
        match ctx.run_part(|| package.ole(ctx))? {
            Ok(Some(ole)) => {
                if let Some(year) = parse_ole_release_year(ole.window()) {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!(ATTRIBUTE_OLE_RELEASE_YEAR),
                        year.to_string(),
                    );
                }
            }
            Ok(None) | Err(_) => {}
        }
    }
    let mut model_body = None;
    let mut parsed_header = None;
    let mut given_up = Vec::new();
    if !ctx.container_only() {
        let model = ctx.run_part(|| {
            stream::read_wrapper(member)
                .and_then(|wrapper| stream::parse_with_wrapper(ctx, member, &wrapper))
        })?;
        match model {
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
    if let Some(body) = model_body {
        let materials_xml = package.materials(ctx, &mut losses)?;
        match ctx.run_part(|| {
            crate::hsf::decode_body(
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
            )
        })? {
            Ok(Ok(())) => {}
            Ok(Err((cause, error))) => given_up.push(give_up_model(ctx, &package, cause, error)?),
            Err(error) => {
                given_up.push(give_up_model(
                    ctx,
                    &package,
                    Cause::Unreadable.of(&error),
                    error,
                )?);
            }
        }
    }
    if !ctx.container_only() {
        if let Some(archive) = package.archive() {
            if let Err(error) = ctx
                .run_part(|| crate::hsf::apply_package_extras(ctx, archive, &mut ir, &mut losses))?
            {
                losses.push(
                    EdrawingsLossCode::AttachmentNotTransferred
                        .note(format!("package extras could not be read: {error}")),
                );
            }
        }
    }
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
    let geometry_transferred = ir.has_transferred_geometry();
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

    #[test]
    fn unreadable_materials_xml_keeps_model_and_reports_loss() {
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let model = crate::test_support::emodel(&header_stream(b"2026-01.00"));
        let mut pkg = archive(&[
            RawEntry::stored("eModel", &model),
            RawEntry::stored("materials.xml", b"<Materials/>"),
        ]);
        // Corrupt the stored payload bytes of materials.xml without updating its CRC-32.
        let needle = b"<Materials/>";
        let pos = pkg
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("materials payload");
        pkg[pos] ^= 0x55;
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, view) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let decoded = decode(&ctx, view)
            .expect("corrupted optional materials.xml must not refuse the whole file");
        assert!(decoded
            .body
            .losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::AppearanceMaterialsUnreadable.kind()));
    }

    #[test]
    fn extracts_ole_release_year_only_for_verified_layout() {
        assert_eq!(super::parse_ole_release_year(&[0_u8; 12]), None);
        assert_eq!(super::parse_ole_release_year(&[0_u8; 8]), None);
        let mut valid = 19_000_u32.to_le_bytes().to_vec();
        valid.extend_from_slice(&[0_u8; 8]);
        assert_eq!(super::parse_ole_release_year(&valid), Some(2026));

        let mut non_multiple = 19_500_u32.to_le_bytes().to_vec();
        non_multiple.extend_from_slice(&[0_u8; 8]);
        assert_eq!(super::parse_ole_release_year(&non_multiple), None);

        let mut dirty_tail = 19_000_u32.to_le_bytes().to_vec();
        dirty_tail.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(super::parse_ole_release_year(&dirty_tail), None);

        let mut overflow = u32::MAX.to_le_bytes().to_vec();
        overflow.extend_from_slice(&[0_u8; 8]);
        assert_eq!(super::parse_ole_release_year(&overflow), None);

        let mut ole = 14_000_u32.to_le_bytes().to_vec();
        ole.extend_from_slice(&[0_u8; 8]);
        let pkg = cadmpeg_test_support::zip_fixture::archive(&[
            cadmpeg_test_support::zip_fixture::RawEntry::stored(
                "eModel",
                &crate::test_support::emodel(&header_stream(b"2021-01.00")),
            ),
            cadmpeg_test_support::zip_fixture::RawEntry::stored("OLE", &ole),
        ]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, view) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let decoded = decode(&ctx, view).unwrap();
        let attrs = &decoded.ir.source.as_ref().unwrap().attributes;
        assert_eq!(
            attrs
                .get(&cadmpeg_core::nonblank_const!("ole_release_year"))
                .map(String::as_str),
            Some("2021")
        );
    }

    #[test]
    fn emodel_expand_part_limit_gives_up_model_without_fusing_session() {
        use cadmpeg_core::decode::ResourceLimits;
        use cadmpeg_ir::unknown::part::Cause;

        let pkg = cadmpeg_test_support::zip_fixture::archive(&[
            cadmpeg_test_support::zip_fixture::RawEntry::stored(
                "eModel",
                &crate::test_support::emodel(&header_stream(b"2021-01.00")),
            ),
        ]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy {
            limits: ResourceLimits {
                max_decompressed_bytes_per_expand: 8,
                ..ResourceLimits::default()
            },
            ..DecodePolicy::default()
        };
        let (ctx, view) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let decoded =
            decode(&ctx, view).expect("part-scoped expand limit must isolate eModel stream");
        assert!(decoded
            .ir
            .native
            .namespace_any("edrawings")
            .and_then(|ns| ns.arenas().get("unknowns"))
            .is_some_and(|arena| !arena.is_empty()));
        assert!(decoded
            .body
            .losses
            .iter()
            .any(|loss| loss.code == Cause::Undecoded.kind()));
        ctx.finish_session()
            .expect("part-scoped expand limit must not fuse session");
    }
}
