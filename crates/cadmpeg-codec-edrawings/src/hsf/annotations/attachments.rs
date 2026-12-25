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

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, EntryRecord};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::roxmltree::Node;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, IdentityKey};
use cadmpeg_ir::report::loss::LossNote;

use super::super::tree::latin1;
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
/// Most dropped attachment items named in one loss message.
// resource-cap: MAX_LISTED = 2
const MAX_LISTED: usize = 5;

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

/// Pre-indexed archive entries for O(log n) exact and normalized lookup.
struct EntryIndex<'b> {
    exact: BTreeMap<&'b str, &'b EntryRecord>,
    normalized: BTreeMap<String, Option<&'b EntryRecord>>,
}

enum Lookup<'b> {
    Found(&'b EntryRecord),
    Ambiguous,
    Missing,
}

impl<'b> EntryIndex<'b> {
    fn new(archive: &'b ArchiveSnapshot<'_>) -> Self {
        let mut exact = BTreeMap::new();
        let mut normalized: BTreeMap<String, Option<&'b EntryRecord>> = BTreeMap::new();
        for entry in archive.entries() {
            exact.entry(entry.name.as_str()).or_insert(entry);
            let norm = entry.name.replace('\\', "/");
            insert_unique(&mut normalized, norm, entry);
            if !entry.uses_utf8_name_encoding() {
                let mapped = cp437_to_latin1(&entry.name).replace('\\', "/");
                insert_unique(&mut normalized, mapped, entry);
            }
        }
        Self { exact, normalized }
    }

    fn find(&self, target: &str) -> Lookup<'b> {
        if let Some(&exact) = self.exact.get(target) {
            return Lookup::Found(exact);
        }
        let norm = target.replace('\\', "/");
        match self.normalized.get(&norm) {
            Some(Some(entry)) => Lookup::Found(entry),
            Some(None) => Lookup::Ambiguous,
            None => Lookup::Missing,
        }
    }
}

fn insert_unique<'b>(
    map: &mut BTreeMap<String, Option<&'b EntryRecord>>,
    key: String,
    entry: &'b EntryRecord,
) {
    map.entry(key)
        .and_modify(|slot| {
            if slot.is_some_and(|prev| prev.name != entry.name) {
                *slot = None;
            }
        })
        .or_insert(Some(entry));
}

fn format_dropped(dropped: &[String]) -> String {
    let shown: Vec<&str> = dropped
        .iter()
        .take(MAX_LISTED)
        .map(String::as_str)
        .collect();
    let more = dropped.len() - shown.len();
    if more > 0 {
        format!(
            "{} attachment items were not transferred: {} and {more} more",
            dropped.len(),
            shown.join("; ")
        )
    } else {
        format!(
            "{} attachment items were not transferred: {}",
            dropped.len(),
            shown.join("; ")
        )
    }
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
    let has_zip = archive.entry(ATTACHMENTS_ZIP).is_some();
    let Some(xml_entry) = archive.entry(ATTACHMENTS_XML) else {
        if has_zip {
            losses.push(EdrawingsLossCode::AttachmentNotTransferred.note(
                "Attachments.zip is present without an attachments.xml manifest; attachments were not transferred",
            ));
        }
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
    let (xml_text, encoding_assumed) = match std::str::from_utf8(xml_view.window()) {
        Ok(text) => (text.to_owned(), false),
        Err(_) => (latin1(xml_view.window()), true),
    };
    if encoding_assumed {
        losses.push(
            EdrawingsLossCode::PropertyEncodingAssumed
                .note("attachments.xml is not valid UTF-8; Latin-1 decoding was assumed"),
        );
    }
    let decls = match parse_attachments_xml(ctx, &xml_text) {
        Ok(Ok(decls)) => decls,
        Ok(Err(reason)) => {
            losses.push(EdrawingsLossCode::AttachmentNotTransferred.note(format!(
                "the attachment manifest could not be parsed and was not transferred: {reason}"
            )));
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    if decls.is_empty() {
        if has_zip {
            losses.push(EdrawingsLossCode::AttachmentNotTransferred.note(
                "attachments.xml declares no attachments beside an existing Attachments.zip",
            ));
        }
        return Ok(());
    }
    let mut admitted = u64_from_index(ir.entity_count());
    let mut dropped = Vec::new();
    let nested = if let Some(zip_entry) = archive.entry(ATTACHMENTS_ZIP) {
        match archive.open(ctx, &zip_entry.name) {
            Ok(view) => match ArchiveSnapshot::new(ctx, view) {
                Ok(snapshot) => {
                    losses.extend(snapshot.recovery_note().map(|note| {
                        EdrawingsLossCode::ContainerDirectoryRecovered
                            .note(format!("{ATTACHMENTS_ZIP}: {note}"))
                    }));
                    Some(snapshot)
                }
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
    let nested_index = nested.as_ref().map(EntryIndex::new);
    let root_index = decls
        .iter()
        .any(|d| d.preview_image.as_deref().is_some_and(|p| !p.is_empty()))
        .then(|| EntryIndex::new(archive));

    let mut next_asset = ir.model.assets.len();
    let mut next_attr = ir.model.attributes.len();
    for (index, decl) in decls.iter().enumerate() {
        'payload: {
            let Some(path) = decl.archive_path.as_deref().filter(|p| !p.is_empty()) else {
                dropped.push(format!("attachment {index} names no archive path"));
                break 'payload;
            };
            let (Some(nested_zip), Some(n_idx)) = (&nested, &nested_index) else {
                record_decl_metadata(ir, &mut next_attr, index, path, decl, None, &mut dropped);
                dropped.push(format!("attachment {index} payload unavailable"));
                break 'payload;
            };
            let entry = match n_idx.find(path) {
                Lookup::Found(entry) => entry,
                Lookup::Ambiguous => {
                    record_decl_metadata(ir, &mut next_attr, index, path, decl, None, &mut dropped);
                    dropped.push(format!(
                        "attachment {index} matches multiple archive entries"
                    ));
                    break 'payload;
                }
                Lookup::Missing => {
                    record_decl_metadata(ir, &mut next_attr, index, path, decl, None, &mut dropped);
                    dropped.push(format!("attachment {index} missing from archive"));
                    break 'payload;
                }
            };
            let size = entry.uncompressed_size;
            let view = match nested_zip.open(ctx, &entry.name) {
                Ok(view) => view,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    record_decl_metadata(
                        ir,
                        &mut next_attr,
                        index,
                        path,
                        decl,
                        Some(size),
                        &mut dropped,
                    );
                    dropped.push(format!("attachment {index} unreadable ({error})"));
                    break 'payload;
                }
            };
            match push_asset(ctx, ir, &mut next_asset, path, view.window())? {
                PushOutcome::Stored(asset_size) => {
                    record_decl_metadata(
                        ir,
                        &mut next_attr,
                        index,
                        path,
                        decl,
                        Some(asset_size),
                        &mut dropped,
                    );
                }
                PushOutcome::Empty => {
                    record_decl_metadata(
                        ir,
                        &mut next_attr,
                        index,
                        path,
                        decl,
                        Some(size),
                        &mut dropped,
                    );
                    dropped.push(format!("attachment {index} payload is empty"));
                }
                PushOutcome::Rejected(reason) => {
                    record_decl_metadata(
                        ir,
                        &mut next_attr,
                        index,
                        path,
                        decl,
                        Some(size),
                        &mut dropped,
                    );
                    dropped.push(format!("attachment {index} payload rejected ({reason})"));
                }
            }
        }
        if let Some(preview_path) = decl.preview_image.as_deref().filter(|p| !p.is_empty()) {
            let lookup = root_index
                .as_ref()
                .map_or(Lookup::Missing, |idx| idx.find(preview_path));
            match lookup {
                Lookup::Found(preview_entry) => match archive.open(ctx, &preview_entry.name) {
                    Ok(view) => {
                        match push_asset(ctx, ir, &mut next_asset, preview_path, view.window())? {
                            PushOutcome::Stored(_) => {}
                            PushOutcome::Empty => {
                                dropped.push(format!("attachment {index} preview is empty"));
                            }
                            PushOutcome::Rejected(reason) => {
                                dropped.push(format!(
                                    "attachment {index} preview rejected ({reason})"
                                ));
                            }
                        }
                    }
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(error) => {
                        dropped.push(format!("attachment {index} preview unreadable ({error})"));
                    }
                },
                Lookup::Ambiguous => {
                    dropped.push(format!(
                        "attachment {index} preview matches multiple entries"
                    ));
                }
                Lookup::Missing => {
                    dropped.push(format!("attachment {index} preview missing"));
                }
            }
        }
    }
    if !dropped.is_empty() {
        losses.push(EdrawingsLossCode::AttachmentNotTransferred.note(format_dropped(&dropped)));
    }
    ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        &mut admitted,
        ADMIT_ATTACHMENT,
    )?;
    ir.finalize();
    Ok(())
}

enum PushOutcome {
    Stored(u64),
    Empty,
    Rejected(String),
}

fn push_asset(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    next_asset: &mut usize,
    name: &str,
    raw: &[u8],
) -> Result<PushOutcome, CodecError> {
    if raw.is_empty() {
        return Ok(PushOutcome::Empty);
    }
    let size = u64_from_index(raw.len());
    ctx.retain_bytes(size, RETAIN_ATTACHMENT)?;
    let Some(data) = AssetData::new(raw.to_vec()) else {
        return Ok(PushOutcome::Empty);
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
    match Asset::try_new(
        id,
        Some(display),
        media_type,
        AssetContent::Embedded { data },
        None,
    ) {
        Ok(asset) => {
            ir.model.assets.push(asset);
            Ok(PushOutcome::Stored(size))
        }
        Err(error) => Ok(PushOutcome::Rejected(error)),
    }
}

fn record_decl_metadata(
    ir: &mut CadIr,
    next_attr: &mut usize,
    index: usize,
    name: &str,
    decl: &AttachmentDecl,
    size_bytes: Option<u64>,
    dropped: &mut Vec<String>,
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
    if let Some(size) = size_bytes {
        match i64::try_from(size) {
            Ok(signed) => push("attachment.size_bytes", AttributeValue::Integer(signed)),
            Err(_) => dropped.push(format!("attachment {index} size exceeds i64 range")),
        }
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

fn parse_attachments_xml(
    ctx: &DecodeContext<'_>,
    xml: &str,
) -> Result<Result<Vec<AttachmentDecl>, String>, CodecError> {
    let document = match ctx.parse_xml(xml, "eDrawings attachments.xml") {
        Ok(document) => document,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => return Ok(Err(error.to_string())),
    };
    let root = document.root_element();
    if root.tag_name().name() != "Attachments" {
        return Ok(Err(format!(
            "unexpected root element <{}>",
            root.tag_name().name()
        )));
    }
    let decls = root
        .children()
        .filter(|node| Node::is_element(node) && node.tag_name().name() == "Attachment")
        .map(|node| AttachmentDecl {
            kind: node.attribute("Type").map(str::to_owned),
            archive_path: node.attribute("File_Archive_Path").map(str::to_owned),
            configuration: node.attribute("Configuration_Name").map(str::to_owned),
            preview_image: node.attribute("Preview_Image").map(str::to_owned),
        })
        .collect();
    Ok(Ok(decls))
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
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(xml.as_bytes(), &arena, &policy).unwrap();
        let decls = parse_attachments_xml(&ctx, xml).unwrap().unwrap();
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

    #[test]
    fn attachments_recovered_from_local_headers_are_charged() {
        let nested = archive(&[RawEntry::stored("sample.stp", b"ISO-10303-21;")]);
        let xml =
            br#"<Attachments><Attachment Type="2" File_Archive_Path="sample.stp"/></Attachments>"#;
        let pkg = archive(&[
            RawEntry::stored("attachments.xml", xml),
            RawEntry::stored(
                "Attachments.zip",
                cadmpeg_test_support::zip_fixture::local_members(&nested),
            ),
        ]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, root).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        super::apply_package_extras(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
        assert_eq!(ir.model.assets.len(), 1);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:#?}");
        };
        assert_eq!(
            loss.code,
            crate::loss::EdrawingsLossCode::ContainerDirectoryRecovered.kind()
        );
    }

    #[test]
    fn embeds_the_preview_of_an_attachment_whose_archive_is_missing() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?><Attachments AttachmentsVersion="1.0" AttachmentsArchivePath="Attachments.zip"><Attachment Type="2" File_Archive_Path="sample.stp" Preview_Image="AttachmentPreviews\sample.jpg"/></Attachments>"#;
        let pkg = archive(&[
            RawEntry::stored("attachments.xml", xml),
            RawEntry::stored("AttachmentPreviews\\sample.jpg", b"\xff\xd8\xff\xe0img"),
        ]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, root).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        super::apply_package_extras(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
        assert_eq!(ir.model.assets.len(), 1);
        assert_eq!(
            ir.model.assets[0]
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("sample.jpg")
        );
        assert!(losses.iter().any(|loss| {
            loss.code == crate::loss::EdrawingsLossCode::AttachmentNotTransferred.kind()
                && loss.message.contains("payload unavailable")
        }));
    }

    #[test]
    fn ignores_commented_attachments_and_reports_missing_previews_and_unusable_manifest() {
        let nested = archive(&[RawEntry::stored("real.stp", b"ISO-10303-21;")]);
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<Attachments AttachmentsVersion="1.0" AttachmentsArchivePath="Attachments.zip">
  <!-- <Attachment Type="2" File_Archive_Path="fake.stp"/> -->
  <Attachment Type="2" File_Archive_Path="real.stp" Configuration_Name="a&gt;b" Preview_Image="AttachmentPreviews\missing.jpg"/>
</Attachments>"#;
        let pkg = archive(&[
            RawEntry::stored("attachments.xml", xml),
            RawEntry::stored("Attachments.zip", &nested),
        ]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, root).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        super::apply_package_extras(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
        let names: Vec<_> = ir
            .model
            .assets
            .iter()
            .filter_map(|a| {
                a.name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
            })
            .collect();
        assert_eq!(names, vec!["real.stp"]);
        assert!(losses.iter().any(|loss| {
            loss.code == crate::loss::EdrawingsLossCode::AttachmentNotTransferred.kind()
                && loss.message.contains("preview missing")
        }));
    }

    #[test]
    fn reports_missing_or_empty_manifest_beside_zip_and_caps_dropped_list() {
        let nested = archive(&[RawEntry::stored("a.stp", b"x")]);
        let pkg = archive(&[RawEntry::stored("Attachments.zip", &nested)]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, root).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        super::apply_package_extras(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
        assert!(losses.iter().any(|loss| {
            loss.code == crate::loss::EdrawingsLossCode::AttachmentNotTransferred.kind()
        }));

        let xml = br#"<?xml version="1.0" encoding="UTF-8"?><Attachments>
            <Attachment Type="2" File_Archive_Path="m0.stp"/>
            <Attachment Type="2" File_Archive_Path="m1.stp"/>
            <Attachment Type="2" File_Archive_Path="m2.stp"/>
            <Attachment Type="2" File_Archive_Path="m3.stp"/>
            <Attachment Type="2" File_Archive_Path="m4.stp"/>
            <Attachment Type="2" File_Archive_Path="m5.stp"/>
            <Attachment Type="2" File_Archive_Path="m6.stp"/>
        </Attachments>"#;
        let pkg2 = archive(&[
            RawEntry::stored("attachments.xml", xml),
            RawEntry::stored("Attachments.zip", &nested),
        ]);
        let (ctx2, root2) = DecodeContext::from_root_bytes(&pkg2, &arena, &policy).unwrap();
        let snapshot2 = ArchiveSnapshot::new(&ctx2, root2).unwrap();
        let mut ir2 = CadIr::empty();
        let mut losses2 = Vec::new();
        super::apply_package_extras(&ctx2, &snapshot2, &mut ir2, &mut losses2).unwrap();
        let loss = losses2
            .iter()
            .find(|l| l.code == crate::loss::EdrawingsLossCode::AttachmentNotTransferred.kind())
            .expect("capped loss");
        assert!(
            loss.message.contains("and 2 more"),
            "unexpected loss message: {}",
            loss.message
        );
    }

    #[test]
    fn parses_latin1_manifest_and_prefixed_attachments_zip() {
        let nested = crate::test_support::prefixed(&archive(&[RawEntry::stored(
            "part.stp",
            b"ISO-10303-21;",
        )]));
        let mut xml = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><Attachments><Attachment Type=\"2\" File_Archive_Path=\"part.stp\" Configuration_Name=\"Caf".to_vec();
        xml.push(0xe9);
        xml.extend_from_slice(br#""/></Attachments>"#);
        let pkg = archive(&[
            RawEntry::stored("attachments.xml", &xml),
            RawEntry::stored("Attachments.zip", &nested),
        ]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, root).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        super::apply_package_extras(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
        assert_eq!(ir.model.assets.len(), 1);
        assert!(ir.model.attributes.iter().any(|attr| {
            attr.name == "attachment.configuration"
                && attr.values == vec![Some(AttributeValue::String("Caf\u{00e9}".to_owned()))]
        }));
        assert!(losses.iter().any(|loss| {
            loss.code == crate::loss::EdrawingsLossCode::PropertyEncodingAssumed.kind()
        }));
    }
}
