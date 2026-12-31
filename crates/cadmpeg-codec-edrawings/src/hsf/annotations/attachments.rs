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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::split_extension;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{cp437_to_latin1, ArchiveSnapshot, EntryRecord};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::roxmltree::Node;
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{image_media_type, Asset, AssetId};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, IdentityKey};
use cadmpeg_ir::report::loss::LossNote;

use super::super::emit::MAX_LISTED;
use super::super::tree::latin1;
use crate::loss::EdrawingsLossCode;
use crate::package::MemberRole;

const ATTACHMENTS_XML: &str = "attachments.xml";
const ATTACHMENTS_ZIP: &str = "Attachments.zip";
const ADMIT_ATTACHMENT: &str = "edrawings_attachment";
const RETAIN_ATTACHMENT: &str = "edrawings_attachment_bytes";

#[derive(Debug, Default, PartialEq, Eq)]
struct AttachmentDecl {
    kind: Option<String>,
    archive_path: Option<String>,
    configuration: Option<String>,
    preview_image: Option<String>,
}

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

/// Transfers `preview.jpg`/`preview.png`, `attachments.xml` /
/// `Attachments.zip` / `AttachmentPreviews`, and reports `*.markup` archive
/// members and unreferenced attachment previews.
pub(crate) fn apply_package_extras<'a>(
    ctx: &DecodeContext<'a>,
    archive: &ArchiveSnapshot<'a>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut markup_count = 0_usize;
    let mut preview_names = BTreeSet::new();
    let mut attachment_previews = BTreeSet::new();
    for entry in archive.entries() {
        match MemberRole::of(&entry.name) {
            MemberRole::Markup => {
                markup_count = markup_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("markup member count overflow"))?;
            }
            MemberRole::Preview => {
                preview_names.insert(entry.name.as_str());
            }
            MemberRole::AttachmentPreview => {
                attachment_previews.insert(entry.name.as_str());
            }
            _ => {}
        }
    }
    if markup_count > 0 {
        losses.push(EdrawingsLossCode::MarkupsDropped.note(format!(
            "{markup_count} markup archive members have no neutral IR type and were not transferred"
        )));
    }
    let mut admitted = u64_from_index(ir.entity_count());
    let mut next_asset = ir.model.assets.len();
    let mut next_attr = ir.model.attributes.len();
    let mut dropped = Vec::new();
    let mut next_preview = 0_usize;
    for name in preview_names {
        match archive.open(ctx, name) {
            Ok(view) => {
                match push_asset(ctx, ir, &mut next_preview, "preview", name, view.window())? {
                    PushOutcome::Stored(_) => {}
                    PushOutcome::Empty => {
                        dropped.push(format!("package preview {name} is empty"));
                    }
                    PushOutcome::Unnamed => {
                        dropped.push(format!(
                            "package preview {name} rejected (asset name must not be empty)"
                        ));
                    }
                }
            }
            Err(error) if error.is_fatal() => return Err(error),
            Err(error) => dropped.push(format!("package preview {name} unreadable ({error})")),
        }
    }
    let mut matched_previews = BTreeSet::new();
    let has_zip = archive.entry(ATTACHMENTS_ZIP).is_some();
    let decls = match archive.entry(ATTACHMENTS_XML) {
        None => {
            if has_zip {
                dropped.push(
                    "Attachments.zip is present without an attachments.xml manifest".to_owned(),
                );
            }
            None
        }
        Some(xml_entry) => match archive.open(ctx, &xml_entry.name) {
            Err(error) if error.is_fatal() => return Err(error),
            Err(error) => {
                dropped.push(format!(
                    "the attachment manifest could not be read ({error})"
                ));
                None
            }
            Ok(xml_view) => {
                let (xml_text, encoding_assumed) = match std::str::from_utf8(xml_view.window()) {
                    Ok(text) => (text.to_owned(), false),
                    Err(_) => (latin1(xml_view.window()), true),
                };
                if encoding_assumed {
                    losses.push(
                        EdrawingsLossCode::PropertyEncodingAssumed.note(
                            "attachments.xml is not valid UTF-8; Latin-1 decoding was assumed",
                        ),
                    );
                }
                match parse_attachments_xml(ctx, &xml_text)? {
                    Ok(decls) if decls.is_empty() => {
                        if has_zip {
                            dropped.push(
                                "attachments.xml declares no attachments beside an existing Attachments.zip"
                                    .to_owned(),
                            );
                        }
                        None
                    }
                    Ok(decls) => Some(decls),
                    Err(reason) => {
                        dropped.push(format!(
                            "the attachment manifest could not be parsed ({reason})"
                        ));
                        None
                    }
                }
            }
        },
    };
    if let Some(decls) = decls {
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
                    Err(error) if error.is_fatal() => return Err(error),
                    Err(error) => {
                        dropped.push(format!("archive unreadable ({error})"));
                        None
                    }
                },
                Err(error) if error.is_fatal() => return Err(error),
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

        for (index, decl) in decls.iter().enumerate() {
            'payload: {
                let Some(path) = decl.archive_path.as_deref().filter(|p| !p.is_empty()) else {
                    dropped.push(format!("attachment {index} names no archive path"));
                    break 'payload;
                };
                let (Some(nested_zip), Some(n_idx)) = (&nested, &nested_index) else {
                    record_decl_metadata(
                        ir,
                        &mut next_attr,
                        index,
                        path,
                        decl,
                        None,
                        &mut dropped,
                    )?;
                    dropped.push(format!("attachment {index} payload unavailable"));
                    break 'payload;
                };
                let entry = match n_idx.find(path) {
                    Lookup::Found(entry) => entry,
                    Lookup::Ambiguous => {
                        record_decl_metadata(
                            ir,
                            &mut next_attr,
                            index,
                            path,
                            decl,
                            None,
                            &mut dropped,
                        )?;
                        dropped.push(format!(
                            "attachment {index} matches multiple archive entries"
                        ));
                        break 'payload;
                    }
                    Lookup::Missing => {
                        record_decl_metadata(
                            ir,
                            &mut next_attr,
                            index,
                            path,
                            decl,
                            None,
                            &mut dropped,
                        )?;
                        dropped.push(format!("attachment {index} missing from archive"));
                        break 'payload;
                    }
                };
                let size = entry.uncompressed_size;
                let view = match nested_zip.open(ctx, &entry.name) {
                    Ok(view) => view,
                    Err(error) if error.is_fatal() => return Err(error),
                    Err(error) => {
                        record_decl_metadata(
                            ir,
                            &mut next_attr,
                            index,
                            path,
                            decl,
                            Some(size),
                            &mut dropped,
                        )?;
                        dropped.push(format!("attachment {index} unreadable ({error})"));
                        break 'payload;
                    }
                };
                match push_asset(ctx, ir, &mut next_asset, "attachment", path, view.window())? {
                    PushOutcome::Stored(asset_size) => {
                        record_decl_metadata(
                            ir,
                            &mut next_attr,
                            index,
                            path,
                            decl,
                            Some(asset_size),
                            &mut dropped,
                        )?;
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
                        )?;
                        dropped.push(format!("attachment {index} payload is empty"));
                    }
                    PushOutcome::Unnamed => {
                        record_decl_metadata(
                            ir,
                            &mut next_attr,
                            index,
                            path,
                            decl,
                            Some(size),
                            &mut dropped,
                        )?;
                        dropped.push(format!(
                            "attachment {index} payload rejected (asset name must not be empty)"
                        ));
                    }
                }
            }
            if let Some(preview_path) = decl.preview_image.as_deref().filter(|p| !p.is_empty()) {
                let lookup = root_index
                    .as_ref()
                    .map_or(Lookup::Missing, |idx| idx.find(preview_path));
                match lookup {
                    Lookup::Found(preview_entry) => {
                        matched_previews.insert(preview_entry.name.as_str());
                        match archive.open(ctx, &preview_entry.name) {
                            Ok(view) => {
                                match push_asset(
                                    ctx,
                                    ir,
                                    &mut next_asset,
                                    "attachment",
                                    preview_path,
                                    view.window(),
                                )? {
                                    PushOutcome::Stored(_) => {}
                                    PushOutcome::Empty => {
                                        dropped
                                            .push(format!("attachment {index} preview is empty"));
                                    }
                                    PushOutcome::Unnamed => {
                                        dropped.push(format!(
                                            "attachment {index} preview rejected (asset name must not be empty)"
                                        ));
                                    }
                                }
                            }
                            Err(error) if error.is_fatal() => return Err(error),
                            Err(error) => {
                                dropped.push(format!(
                                    "attachment {index} preview unreadable ({error})"
                                ));
                            }
                        }
                    }
                    Lookup::Ambiguous => {
                        let norm = preview_path.replace('\\', "/");
                        for entry in archive.entries() {
                            if MemberRole::of(&entry.name) != MemberRole::AttachmentPreview {
                                continue;
                            }
                            if entry.name.replace('\\', "/") == norm
                                || (!entry.uses_utf8_name_encoding()
                                    && cp437_to_latin1(&entry.name).replace('\\', "/") == norm)
                            {
                                matched_previews.insert(entry.name.as_str());
                            }
                        }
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
    }
    for name in attachment_previews {
        if !matched_previews.contains(name) {
            dropped.push(format!("unreferenced attachment preview {name}"));
        }
    }
    if !dropped.is_empty() {
        losses.push(EdrawingsLossCode::AttachmentNotTransferred.note(format!(
            "{} attachment items were not transferred: {}",
            dropped.len(),
            NamedCount::showing(MAX_LISTED).with(&dropped).separated("; ")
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

enum PushOutcome {
    Stored(u64),
    Empty,
    Unnamed,
}

fn push_asset(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    next_asset: &mut usize,
    prefix: &str,
    name: &str,
    raw: &[u8],
) -> Result<PushOutcome, CodecError> {
    let id = AssetId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "asset"),
        IdentityKey::encode_segment(&format!("{prefix}-{}", *next_asset)),
    );
    let display = name
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(name);
    if display.trim().is_empty() && !raw.is_empty() {
        return Ok(PushOutcome::Unnamed);
    }
    let media_type = media_type_for_name(display);
    let asset = Asset::embed(ctx, RETAIN_ATTACHMENT, id, Some(display), media_type, raw)?;
    let Some(asset) = asset else {
        return Ok(PushOutcome::Empty);
    };
    *next_asset = next_asset
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("attachment asset index overflow"))?;
    ir.model.assets.push(asset);
    Ok(PushOutcome::Stored(u64_from_index(raw.len())))
}

fn record_decl_metadata(
    ir: &mut CadIr,
    next_attr: &mut usize,
    index: usize,
    name: &str,
    decl: &AttachmentDecl,
    size_bytes: Option<u64>,
    dropped: &mut Vec<String>,
) -> Result<(), CodecError> {
    let prefix = format!("attachment-{index}");
    let mut push = |key: &str, value: AttributeValue| -> Result<(), CodecError> {
        let id = AttributeId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "attribute"),
            super::next_key(next_attr, &prefix)?,
        );
        ir.model.attributes.push(SourceAttribute {
            values: vec![Some(value)],
            ..SourceAttribute::new(id, AttributeTarget::Document.into(), key.to_owned())
        });
        Ok(())
    };
    push("attachment.name", AttributeValue::String(name.to_owned()))?;
    if let Some(kind) = decl.kind.as_deref().filter(|s| !s.is_empty()) {
        push("attachment.type", AttributeValue::String(kind.to_owned()))?;
    }
    if let Some(config) = decl.configuration.as_deref().filter(|s| !s.is_empty()) {
        push(
            "attachment.configuration",
            AttributeValue::String(config.to_owned()),
        )?;
    }
    if let Some(size) = size_bytes {
        match i64::try_from(size) {
            Ok(signed) => push("attachment.size_bytes", AttributeValue::Integer(signed))?,
            Err(_) => dropped.push(format!("attachment {index} size exceeds i64 range")),
        }
    }
    Ok(())
}

fn media_type_for_name(name: &str) -> Option<&'static str> {
    let extension = split_extension(name)?.1.to_ascii_lowercase();
    match extension.as_str() {
        "stp" | "step" => Some("application/step"),
        "pdf" => Some("application/pdf"),
        "xml" => Some("application/xml"),
        "txt" => Some("text/plain"),
        _ => image_media_type(name),
    }
}

fn parse_attachments_xml(
    ctx: &DecodeContext<'_>,
    xml: &str,
) -> Result<Result<Vec<AttachmentDecl>, String>, CodecError> {
    let document = match ctx.parse_xml(xml, "eDrawings attachments.xml") {
        Ok(document) => document,
        Err(error) if error.is_fatal() => return Err(error),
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
    use super::cp437_to_latin1;
    use cadmpeg_container::ArchiveSnapshot;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::attributes::AttributeValue;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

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

    #[test]
    fn reports_unreferenced_and_orphan_attachment_previews() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();

        // Orphan AttachmentPreviews entry with no attachments.xml and no Attachments.zip.
        let orphan_pkg = archive(&[RawEntry::stored(
            "AttachmentPreviews\\orphan.jpg",
            b"\xff\xd8\xff\xe0img",
        )]);
        let (ctx, root) = DecodeContext::from_root_bytes(&orphan_pkg, &arena, &policy).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, root).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        super::apply_package_extras(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
        assert!(
            losses
                .iter()
                .any(|l| l.code == crate::loss::EdrawingsLossCode::AttachmentNotTransferred.kind()),
            "expected AttachmentNotTransferred for orphan preview without manifest, got {losses:?}"
        );

        // Unreferenced AttachmentPreviews entry alongside a valid manifest entry.
        let nested = archive(&[RawEntry::stored("sample.stp", b"ISO-10303-21;")]);
        let xml = br#"<Attachments><Attachment Type="2" File_Archive_Path="sample.stp" Preview_Image="AttachmentPreviews\used.jpg"/></Attachments>"#;
        let extra_pkg = archive(&[
            RawEntry::stored("attachments.xml", xml),
            RawEntry::stored("Attachments.zip", &nested),
            RawEntry::stored("AttachmentPreviews\\used.jpg", b"\xff\xd8\xff\xe0used"),
            RawEntry::stored("AttachmentPreviews\\extra.jpg", b"\xff\xd8\xff\xe0extra"),
        ]);
        let (ctx2, root2) = DecodeContext::from_root_bytes(&extra_pkg, &arena, &policy).unwrap();
        let snapshot2 = ArchiveSnapshot::new(&ctx2, root2).unwrap();
        let mut ir2 = CadIr::empty();
        let mut losses2 = Vec::new();
        super::apply_package_extras(&ctx2, &snapshot2, &mut ir2, &mut losses2).unwrap();
        assert!(
            losses2
                .iter()
                .any(|l| l.code == crate::loss::EdrawingsLossCode::AttachmentNotTransferred.kind()),
            "expected AttachmentNotTransferred for unreferenced preview, got {losses2:?}"
        );
    }

    #[test]
    fn embeds_package_preview_image_member() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let pkg = archive(&[RawEntry::stored("preview.jpg", b"\xff\xd8\xff\xe0preview")]);
        let (ctx, root) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, root).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        super::apply_package_extras(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
        assert!(
            ir.model.assets.iter().any(|a| {
                a.id.as_str().starts_with("edrawings:model:asset#preview-")
                    && a.name
                        .as_ref()
                        .map(cadmpeg_core::text::NonBlankString::as_str)
                        == Some("preview.jpg")
            }),
            "expected preview.jpg asset with preview- id prefix, got assets={:?} losses={:?}",
            ir.model.assets,
            losses
        );
    }

    #[test]
    fn ambiguous_preview_image_is_not_double_reported() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let nested = archive(&[RawEntry::stored("sample.stp", b"ISO-10303-21;")]);
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Attachments><Attachment Type=\"2\" File_Archive_Path=\"sample.stp\" Preview_Image=\"AttachmentPreviews/caf\u{00e9}.jpg\"/></Attachments>".as_bytes();
        let pkg = archive(&[
            RawEntry::stored("attachments.xml", xml),
            RawEntry::stored("Attachments.zip", &nested),
            RawEntry::stored("AttachmentPreviews\\caf\u{00e9}.jpg", b"\xff\xd8\xff\xe0a")
                .with_flags(0x0800),
            RawEntry::stored("AttachmentPreviews\\caf\u{0398}.jpg", b"\xff\xd8\xff\xe0b"),
        ]);
        let (ctx, root) = DecodeContext::from_root_bytes(&pkg, &arena, &policy).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, root).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        super::apply_package_extras(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
        let note = losses
            .iter()
            .find(|l| l.code == crate::loss::EdrawingsLossCode::AttachmentNotTransferred.kind())
            .expect("expected AttachmentNotTransferred for ambiguous preview");
        assert!(
            note.message.starts_with("1 attachment items")
                && note.message.contains("matches multiple entries"),
            "ambiguous preview should be reported once without unreferenced duplicates: {}",
            note.message
        );
        assert!(
            !note.message.contains("unreferenced attachment preview"),
            "unexpected duplicate unreferenced preview report: {}",
            note.message
        );
    }
}
