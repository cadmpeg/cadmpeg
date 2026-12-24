// SPDX-License-Identifier: Apache-2.0
//! Package-level attachment and markup projection into neutral assets,
//! attributes, and losses.
//!
//! `attachments.xml` declares embedded files stored in `Attachments.zip` and
//! optional preview images under `AttachmentPreviews`. Each embedded payload
//! becomes a document [`Asset`], while its attachment type, configuration
//! name, and uncompressed byte count attach as document [`SourceAttribute`]s.
//! `*.markup` archive members have no neutral type and are counted in a
//! `annotation.markups-dropped` loss.

use cadmpeg_container::{ArchiveSnapshot, EntryRecord};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, IdentityKey};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::EdrawingsLossCode;

/// Name of the attachment manifest member.
const ATTACHMENTS_XML: &str = "attachments.xml";
/// Name of the nested attachment archive member.
const ATTACHMENTS_ZIP: &str = "Attachments.zip";
/// Suffix of markup archive members.
const MARKUP_SUFFIX: &str = ".markup";
/// Operation name for entity admission.
const ADMIT_ATTACHMENT: &str = "edrawings_attachment";
/// Operation name for retained embedded attachment bytes.
const RETAIN_ATTACHMENT: &str = "edrawings_attachment_bytes";

/// High half (0x80..=0xFF) of code page 437 in Unicode order, matching the
/// legacy ZIP entry-name decoding performed by `cadmpeg-container`.
const CP437_HIGH: [char; 128] = [
    '\u{00c7}', '\u{00fc}', '\u{00e9}', '\u{00e2}', '\u{00e4}', '\u{00e0}', '\u{00e5}', '\u{00e7}',
    '\u{00ea}', '\u{00eb}', '\u{00e8}', '\u{00ef}', '\u{00ee}', '\u{00ec}', '\u{00c4}', '\u{00c5}',
    '\u{00c9}', '\u{00e6}', '\u{00c6}', '\u{00f4}', '\u{00f6}', '\u{00f2}', '\u{00fb}', '\u{00f9}',
    '\u{00ff}', '\u{00d6}', '\u{00dc}', '\u{00a2}', '\u{00a3}', '\u{00a5}', '\u{20a7}', '\u{0192}',
    '\u{00e1}', '\u{00ed}', '\u{00f3}', '\u{00fa}', '\u{00f1}', '\u{00d1}', '\u{00aa}', '\u{00ba}',
    '\u{00bf}', '\u{2310}', '\u{00ac}', '\u{00bd}', '\u{00bc}', '\u{00a1}', '\u{00ab}', '\u{00bb}',
    '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{2561}', '\u{2562}', '\u{2556}',
    '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255d}', '\u{255c}', '\u{255b}', '\u{2510}',
    '\u{2514}', '\u{2534}', '\u{252c}', '\u{251c}', '\u{2500}', '\u{253c}', '\u{255e}', '\u{255f}',
    '\u{255a}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256c}', '\u{2567}',
    '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}', '\u{2552}', '\u{2553}', '\u{256b}',
    '\u{256a}', '\u{2518}', '\u{250c}', '\u{2588}', '\u{2584}', '\u{258c}', '\u{2590}', '\u{2580}',
    '\u{03b1}', '\u{00df}', '\u{0393}', '\u{03c0}', '\u{03a3}', '\u{03c3}', '\u{00b5}', '\u{03c4}',
    '\u{03a6}', '\u{0398}', '\u{03a9}', '\u{03b4}', '\u{221e}', '\u{03c6}', '\u{03b5}', '\u{2229}',
    '\u{2261}', '\u{00b1}', '\u{2265}', '\u{2264}', '\u{2320}', '\u{2321}', '\u{00f7}', '\u{2248}',
    '\u{00b0}', '\u{2219}', '\u{00b7}', '\u{221a}', '\u{207f}', '\u{00b2}', '\u{25a0}', '\u{00a0}',
];

/// One `<Attachment .../>` entry from `attachments.xml`.
#[derive(Debug, Default, PartialEq, Eq)]
struct AttachmentDecl {
    kind: Option<String>,
    archive_path: Option<String>,
    configuration: Option<String>,
    preview_image: Option<String>,
}

/// Transfers `attachments.xml` / `Attachments.zip` / preview images and
/// reports `*.markup` archive members.
pub(crate) fn apply_package_extras<'a>(
    ctx: &DecodeContext<'a>,
    archive: &ArchiveSnapshot<'a>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let markup_count = archive
        .entries()
        .iter()
        .filter(|entry| entry.name.ends_with(MARKUP_SUFFIX))
        .count();
    if markup_count > 0 {
        losses.push(EdrawingsLossCode::MarkupsDropped.note(format!(
            "{markup_count} markup archive members have no neutral IR type and were not transferred"
        )));
    }
    let Some(xml_entry) = archive.entry(ATTACHMENTS_XML) else {
        return Ok(());
    };
    let xml_view = match archive.open(ctx, &xml_entry.name) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(EdrawingsLossCode::AttachmentNotTransferred.note(format!(
                "the attachment manifest could not be read and was not transferred: {error}"
            )));
            return Ok(());
        }
    };
    let xml_text = std::str::from_utf8(xml_view.window())
        .map_or_else(|_| latin1_str(xml_view.window()), str::to_owned);
    let decls = parse_attachments_xml(&xml_text);
    if decls.is_empty() {
        return Ok(());
    }
    let mut admitted = u64_from_index(ir.entity_count());
    let mut dropped = Vec::new();
    let nested = if let Some(zip_entry) = archive.entry(ATTACHMENTS_ZIP) {
        match archive.open(ctx, &zip_entry.name) {
            Ok(view) => match ArchiveSnapshot::new(ctx, view) {
                Ok(snapshot) => Some(snapshot),
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    dropped.push(format!("archive unreadable ({error})"));
                    None
                }
            },
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                dropped.push(format!("archive unreadable ({error})"));
                None
            }
        }
    } else {
        dropped.push("attachment archive missing".to_owned());
        None
    };

    let mut next_asset = ir.model.assets.len();
    let mut next_attr = ir.model.attributes.len();
    for (index, decl) in decls.iter().enumerate() {
        let Some(path) = decl.archive_path.as_deref().filter(|p| !p.is_empty()) else {
            dropped.push(format!("attachment {index} names no archive path"));
            continue;
        };
        let Some(ref nested_zip) = nested else {
            record_decl_metadata(ir, &mut next_attr, index, path, decl, None);
            dropped.push(format!("attachment {index} payload unavailable"));
            continue;
        };
        let Some(entry) = find_entry(nested_zip, path) else {
            record_decl_metadata(ir, &mut next_attr, index, path, decl, None);
            dropped.push(format!("attachment {index} missing from archive"));
            continue;
        };
        let size = entry.uncompressed_size;
        let data = match nested_zip.open(ctx, &entry.name) {
            Ok(view) => view.window().to_vec(),
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                record_decl_metadata(ir, &mut next_attr, index, path, decl, Some(size));
                dropped.push(format!("attachment {index} unreadable ({error})"));
                continue;
            }
        };
        match push_asset(ctx, ir, &mut next_asset, path, data) {
            Ok(Some(asset_size)) => {
                record_decl_metadata(ir, &mut next_attr, index, path, decl, Some(asset_size));
            }
            Ok(None) => {
                record_decl_metadata(ir, &mut next_attr, index, path, decl, Some(size));
                dropped.push(format!("attachment {index} payload is empty"));
            }
            Err(error) => return Err(error),
        }
        if let Some(preview_path) = decl.preview_image.as_deref().filter(|p| !p.is_empty()) {
            if let Some(preview_entry) = find_entry(archive, preview_path) {
                match archive.open(ctx, &preview_entry.name) {
                    Ok(view) => {
                        if push_asset(
                            ctx,
                            ir,
                            &mut next_asset,
                            preview_path,
                            view.window().to_vec(),
                        )?
                        .is_none()
                        {
                            dropped.push(format!("attachment {index} preview is empty"));
                        }
                    }
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(_) => {
                        dropped.push(format!("attachment {index} preview unreadable"));
                    }
                }
            }
        }
    }
    if !dropped.is_empty() {
        losses.push(EdrawingsLossCode::AttachmentNotTransferred.note(format!(
            "{} attachment items were not transferred: {}",
            dropped.len(),
            dropped.join("; ")
        )));
    }
    ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        &mut admitted,
        ADMIT_ATTACHMENT,
    )?;
    ir.finalize();
    Ok(())
}

fn push_asset(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    next_asset: &mut usize,
    name: &str,
    bytes: Vec<u8>,
) -> Result<Option<u64>, CodecError> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let size = u64_from_index(bytes.len());
    ctx.retain_bytes(size, RETAIN_ATTACHMENT)?;
    let Some(data) = AssetData::new(bytes) else {
        return Ok(None);
    };
    let id = AssetId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "asset"),
        IdentityKey::encode_segment(&format!("attachment-{}", *next_asset)),
    );
    *next_asset += 1;
    let display = name
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(name)
        .to_owned();
    let media_type = media_type_for_name(display.as_str()).map(str::to_owned);
    if let Ok(asset) = Asset::try_new(
        id,
        Some(display),
        media_type,
        AssetContent::Embedded { data },
        None,
    ) {
        ir.model.assets.push(asset);
        Ok(Some(size))
    } else {
        Ok(None)
    }
}

fn record_decl_metadata(
    ir: &mut CadIr,
    next_attr: &mut usize,
    index: usize,
    name: &str,
    decl: &AttachmentDecl,
    size_bytes: Option<u64>,
) {
    let mut push = |key: &str, value: AttributeValue| {
        let id = AttributeId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "attribute"),
            IdentityKey::encode_segment(&format!("attachment-{index}-{}", *next_attr)),
        );
        *next_attr += 1;
        ir.model.attributes.push(SourceAttribute {
            id,
            target: AttributeTarget::Document.into(),
            name: key.to_owned(),
            values: vec![Some(value)],
        });
    };
    push("attachment.name", AttributeValue::String(name.to_owned()));
    if let Some(kind) = decl.kind.as_deref().filter(|s| !s.is_empty()) {
        push("attachment.type", AttributeValue::String(kind.to_owned()));
    }
    if let Some(config) = decl.configuration.as_deref().filter(|s| !s.is_empty()) {
        push(
            "attachment.configuration",
            AttributeValue::String(config.to_owned()),
        );
    }
    if let Some(size) = size_bytes.and_then(|v| i64::try_from(v).ok()) {
        push("attachment.size_bytes", AttributeValue::Integer(size));
    }
}

fn media_type_for_name(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "stp" | "step" => Some("application/step"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "pdf" => Some("application/pdf"),
        "xml" => Some("application/xml"),
        "txt" => Some("text/plain"),
        _ => None,
    }
}

fn find_entry<'b>(archive: &'b ArchiveSnapshot<'_>, target: &str) -> Option<&'b EntryRecord> {
    if let Some(exact) = archive.entry(target) {
        return Some(exact);
    }
    let normalized = target.replace('\\', "/");
    archive.entries().iter().find(|entry| {
        if entry.name.replace('\\', "/") == normalized {
            return true;
        }
        !entry.uses_utf8_name_encoding()
            && cp437_to_latin1(&entry.name).replace('\\', "/") == normalized
    })
}

fn cp437_to_latin1(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii() {
                ch
            } else if let Some(byte) = CP437_HIGH
                .iter()
                .position(|&c| c == ch)
                .and_then(|offset| u8::try_from(offset).ok())
                .and_then(|offset| 0x80_u8.checked_add(offset))
            {
                char::from(byte)
            } else {
                ch
            }
        })
        .collect()
}

fn latin1_str(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn parse_attachments_xml(xml: &str) -> Vec<AttachmentDecl> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<Attachment") {
        let after = &rest[start + "<Attachment".len()..];
        let Some(first) = after.chars().next() else {
            break;
        };
        if !first.is_ascii_whitespace() {
            rest = after;
            continue;
        }
        let Some(end) = after.find('>') else {
            break;
        };
        let attrs = &after[..end];
        let mut decl = AttachmentDecl::default();
        for (key, value) in xml_attributes(attrs) {
            match key {
                "Type" => decl.kind = Some(value),
                "File_Archive_Path" => decl.archive_path = Some(value),
                "Configuration_Name" => decl.configuration = Some(value),
                "Preview_Image" => decl.preview_image = Some(value),
                _ => {}
            }
        }
        out.push(decl);
        rest = &after[end + 1..];
    }
    out
}

fn xml_attributes(mut input: &str) -> Vec<(&str, String)> {
    let mut attrs = Vec::new();
    loop {
        input = input.trim_start();
        if input.is_empty() || input.starts_with('/') {
            break;
        }
        let Some(eq) = input.find('=') else {
            break;
        };
        let key = input[..eq].trim();
        let after_eq = input[eq + 1..].trim_start();
        let Some(quote) = after_eq.chars().next().filter(|&c| c == '"' || c == '\'') else {
            break;
        };
        let body = &after_eq[quote.len_utf8()..];
        let Some(close) = body.find(quote) else {
            break;
        };
        attrs.push((key, unescape_xml(&body[..close])));
        input = &body[close + quote.len_utf8()..];
    }
    attrs
}

fn unescape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with('#') => {
                let code = if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    entity[1..].parse::<u32>().ok()
                };
                if let Some(ch) = code.and_then(char::from_u32) {
                    out.push(ch);
                } else {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::{cp437_to_latin1, parse_attachments_xml, AttachmentDecl};
    use cadmpeg_container::ArchiveSnapshot;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::attributes::AttributeValue;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

    #[test]
    fn parses_attachment_manifest_attributes() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Attachments AttachmentsVersion="1.0" AttachmentsArchivePath="Attachments.zip"><Attachment Type="2" File_Archive_Path="part&amp;a.stp" Configuration_Name="Cfg &quot;1&quot;" Preview_Image="AttachmentPreviews\part.jpg"/></Attachments>"#;
        let decls = parse_attachments_xml(xml);
        assert_eq!(
            decls,
            vec![AttachmentDecl {
                kind: Some("2".to_owned()),
                archive_path: Some("part&a.stp".to_owned()),
                configuration: Some("Cfg \"1\"".to_owned()),
                preview_image: Some("AttachmentPreviews\\part.jpg".to_owned()),
            }]
        );
    }

    #[test]
    fn maps_cp437_high_bytes_back_to_latin1() {
        assert_eq!(cp437_to_latin1("caf\u{0398}.stp"), "caf\u{00e9}.stp");
    }

    #[test]
    fn embeds_nested_attachments_and_charges_markups() {
        let nested = archive(&[RawEntry::stored("sample.stp", b"ISO-10303-21;")]);
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?><Attachments AttachmentsVersion="1.0" AttachmentsArchivePath="Attachments.zip"><Attachment Type="2" File_Archive_Path="sample.stp" Configuration_Name="Default" Preview_Image="AttachmentPreviews\sample.jpg"/></Attachments>"#;
        let pkg = archive(&[
            RawEntry::stored("attachments.xml", xml),
            RawEntry::stored("Attachments.zip", &nested),
            RawEntry::stored("AttachmentPreviews\\sample.jpg", b"\xff\xd8\xff\xe0img"),
            RawEntry::stored("notes.markup", b"markup"),
        ]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, root).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        super::apply_package_extras(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
        assert_eq!(ir.model.assets.len(), 2);
        assert_eq!(
            ir.model.assets[0]
                .media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("application/step")
        );
        assert_eq!(
            ir.model.assets[1]
                .media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("image/jpeg")
        );
        assert!(ir
            .model
            .attributes
            .iter()
            .any(|attr| attr.name == "attachment.configuration"
                && attr.values == vec![Some(AttributeValue::String("Default".to_owned()))]));
        assert!(losses
            .iter()
            .any(|loss| { loss.code == crate::loss::EdrawingsLossCode::MarkupsDropped.kind() }));
    }
}
