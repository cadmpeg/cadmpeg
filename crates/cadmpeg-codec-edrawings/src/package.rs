// SPDX-License-Identifier: Apache-2.0
//! The eDrawings package: ZIP archives (plain or preceded by the 92-byte
//! archive prefix), member roles, repeated central names, and bare HSF model
//! streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{ArchiveSnapshot, EntryRecord};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ContainerKind;

use crate::layout::archive_prefix;
use crate::loss::EdrawingsLossCode;
use crate::stream;

pub(crate) const MODEL_MEMBER: &str = "eModel";
const PREVIEW_JPEG_MEMBER: &str = "preview.jpg";
const PREVIEW_PNG_MEMBER: &str = "preview.png";
const SCENE_MEMBER: &str = "scene.xml";
const MATERIALS_MEMBER: &str = "materials.xml";
const PROPERTIES_MEMBER: &str = "FileProperties.xml";
const OLE_MEMBER: &str = "OLE";
const ATTACHMENTS_MEMBER: &str = "attachments.xml";
const ATTACHMENT_ARCHIVE_MEMBER: &str = "Attachments.zip";
const MARKUP_SUFFIX: &str = ".markup";
const ATTACHMENT_PREVIEW_PREFIX_WIN: &str = "AttachmentPreviews\\";
const ATTACHMENT_PREVIEW_PREFIX_POSIX: &str = "AttachmentPreviews/";

pub(crate) const ARCHIVE_PREFIX_LEN: usize = archive_prefix::LEN;

/// Whether `bytes` begins with the fixed header and sentinel of the 92-byte
/// eDrawings archive prefix.
pub(crate) fn has_archive_prefix(bytes: &[u8]) -> bool {
    let Some(label_end) = archive_prefix::LABEL.checked_add(archive_prefix::LABEL_VALUE.len())
    else {
        return false;
    };
    bytes.len() >= archive_prefix::LEN
        && bytes.starts_with(&archive_prefix::MAGIC_VALUE)
        && bytes.get(archive_prefix::LABEL..label_end) == Some(&archive_prefix::LABEL_VALUE)
        && View::u32_le_at(bytes, archive_prefix::SENTINEL) == Some(archive_prefix::SENTINEL_VALUE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemberRole {
    Model,
    Preview,
    Scene,
    Materials,
    Properties,
    Ole,
    Attachments,
    AttachmentArchive,
    AttachmentPreview,
    Markup,
    Other,
}

impl MemberRole {
    pub(crate) fn of(name: &str) -> Self {
        match name {
            MODEL_MEMBER => Self::Model,
            PREVIEW_JPEG_MEMBER | PREVIEW_PNG_MEMBER => Self::Preview,
            SCENE_MEMBER => Self::Scene,
            MATERIALS_MEMBER => Self::Materials,
            PROPERTIES_MEMBER => Self::Properties,
            OLE_MEMBER => Self::Ole,
            ATTACHMENTS_MEMBER => Self::Attachments,
            ATTACHMENT_ARCHIVE_MEMBER => Self::AttachmentArchive,
            _ if is_attachment_preview(name) => Self::AttachmentPreview,
            _ if name.ends_with(MARKUP_SUFFIX) => Self::Markup,
            _ => Self::Other,
        }
    }

    pub(crate) const fn container_role(self) -> ContainerRole {
        match self {
            Self::Model => ContainerRole::ModelData,
            Self::Preview => ContainerRole::PreviewImage,
            Self::Scene | Self::Markup => ContainerRole::Auxiliary,
            Self::Materials => ContainerRole::MaterialTexture,
            Self::Properties => ContainerRole::Properties,
            Self::Ole => ContainerRole::Opaque,
            Self::Attachments => ContainerRole::Manifest,
            Self::AttachmentArchive => ContainerRole::NestedArchive,
            Self::AttachmentPreview => ContainerRole::Thumbnail,
            Self::Other => ContainerRole::Other,
        }
    }
}

fn is_attachment_preview(name: &str) -> bool {
    let rest = name
        .strip_prefix(ATTACHMENT_PREVIEW_PREFIX_WIN)
        .or_else(|| name.strip_prefix(ATTACHMENT_PREVIEW_PREFIX_POSIX));
    rest.is_some_and(|file| {
        !file.is_empty()
            && !file.contains('/')
            && !file.contains('\\')
            && file.rsplit_once('.').is_some_and(|(_, ext)| {
                ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("png")
            })
    })
}

pub(crate) fn is_model_name(name: &str) -> bool {
    MemberRole::of(name) == MemberRole::Model
}

/// An admitted package: either a ZIP archive (optionally prefixed) or a bare
/// HSF model stream.
pub(crate) enum Package<'a> {
    Zip {
        root: View<'a>,
        archive: ArchiveSnapshot<'a>,
        prefix_bytes: usize,
        differing_duplicates: Vec<String>,
    },
    RawModel {
        model: View<'a>,
    },
}

impl<'a> Package<'a> {
    /// Opens a bare HSF stream or a ZIP archive and requires `eModel`.
    /// Repeated ZIP central entry names are retained; identical duplicates
    /// produce no loss, while differing duplicates are recorded.
    pub(crate) fn open(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, CodecError> {
        if stream::declared_version(root).is_some() {
            return Ok(Self::RawModel { model: root });
        }
        let prefix_bytes = if has_archive_prefix(root.window()) {
            ARCHIVE_PREFIX_LEN
        } else {
            0
        };
        let archive = ArchiveSnapshot::with_repeated_names(ctx, root)?;
        if archive.entry(MODEL_MEMBER).is_none() {
            return Err(CodecError::WrongFormat(
                "not an eDrawings package: the archive has no eModel member".into(),
            ));
        }
        let differing_duplicates = differing_duplicate_names(root, archive.entries());
        Ok(Self::Zip {
            root,
            archive,
            prefix_bytes,
            differing_duplicates,
        })
    }

    pub(crate) const fn container_kind(&self) -> ContainerKind {
        match self {
            Self::Zip { .. } => ContainerKind::Zip,
            Self::RawModel { .. } => ContainerKind::Stream,
        }
    }

    pub(crate) const fn prefix_bytes(&self) -> usize {
        match self {
            Self::Zip { prefix_bytes, .. } => *prefix_bytes,
            Self::RawModel { .. } => 0,
        }
    }

    pub(crate) fn model(&self, ctx: &DecodeContext<'a>) -> Result<View<'a>, CodecError> {
        match self {
            Self::Zip { archive, .. } => archive.open(ctx, MODEL_MEMBER),
            Self::RawModel { model } => Ok(*model),
        }
    }

    pub(crate) fn materials(
        &self,
        ctx: &DecodeContext<'a>,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<View<'a>>, CodecError> {
        match self {
            Self::Zip { archive, .. } => {
                if archive.entry(MATERIALS_MEMBER).is_none() {
                    return Ok(None);
                }
                match ctx.run_part(|| archive.open(ctx, MATERIALS_MEMBER))? {
                    Ok(view) => Ok(Some(view)),
                    Err(error) => {
                        losses.push(EdrawingsLossCode::AppearanceMaterialsUnreadable.note(
                            format!("materials.xml could not be opened from the package and was ignored ({error})"),
                        ));
                        Ok(None)
                    }
                }
            }
            Self::RawModel { .. } => Ok(None),
        }
    }

    pub(crate) fn ole(&self, ctx: &DecodeContext<'a>) -> Result<Option<View<'a>>, CodecError> {
        match self {
            Self::Zip { archive, .. } => {
                if archive.entry(OLE_MEMBER).is_none() {
                    return Ok(None);
                }
                archive.open(ctx, OLE_MEMBER).map(Some)
            }
            Self::RawModel { .. } => Ok(None),
        }
    }

    pub(crate) fn stored_model(&self) -> Result<View<'a>, CodecError> {
        match self {
            Self::Zip { root, archive, .. } => archive.stored_member(*root, MODEL_MEMBER),
            Self::RawModel { model } => Ok(*model),
        }
    }

    pub(crate) fn archive(&self) -> Option<&ArchiveSnapshot<'a>> {
        match self {
            Self::Zip { archive, .. } => Some(archive),
            Self::RawModel { .. } => None,
        }
    }

    pub(crate) fn member_count(&self) -> usize {
        match self {
            Self::Zip { archive, .. } => archive.entries().len(),
            Self::RawModel { .. } => 1,
        }
    }

    pub(crate) fn entries(&self) -> Vec<ContainerEntry> {
        match self {
            Self::Zip { archive, .. } => {
                archive.container_entries(|name| MemberRole::of(name).container_role())
            }
            Self::RawModel { model } => vec![ContainerEntry {
                name: MODEL_MEMBER.to_owned(),
                role: ContainerRole::ModelData,
                storage: cadmpeg_core::container::EntryStorage::verbatim(
                    cadmpeg_core::container::VerbatimLabel::Stored,
                    u64_from_index(model.window().len()),
                ),
                attributes: BTreeMap::new(),
            }],
        }
    }

    pub(crate) fn recovery_loss(&self) -> Option<LossNote> {
        match self {
            Self::Zip { archive, .. } => archive
                .recovery_note()
                .map(|note| EdrawingsLossCode::ContainerDirectoryRecovered.note(note)),
            Self::RawModel { .. } => None,
        }
    }

    /// The losses of an eDrawings package: recovery, differing repeated
    /// members, and the dialect classification loss, in that order.
    pub(crate) fn losses(&self, classification_loss: Option<LossNote>) -> Vec<LossNote> {
        self.recovery_loss()
            .into_iter()
            .chain(self.duplicate_loss())
            .chain(classification_loss)
            .collect()
    }

    /// The loss charged when repeated ZIP central entry names carry differing
    /// metadata or payloads. Identical duplicates produce no loss.
    pub(crate) fn duplicate_loss(&self) -> Option<LossNote> {
        match self {
            Self::Zip {
                differing_duplicates,
                ..
            } if !differing_duplicates.is_empty() => {
                Some(EdrawingsLossCode::ContainerDuplicateMember.note(format!(
                    "repeated ZIP central entries differ for {}; kept the first declaration",
                    differing_duplicates.join(", ")
                )))
            }
            _ => None,
        }
    }
}

fn differing_duplicate_names(root: View<'_>, entries: &[EntryRecord]) -> Vec<String> {
    let mut first: BTreeMap<&str, &EntryRecord> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut differing: Vec<String> = Vec::new();
    for entry in entries {
        let Some(earlier) = first.insert(entry.name.as_str(), entry) else {
            continue;
        };
        if !earlier.same_member_as(entry, root) && seen.insert(entry.name.as_str()) {
            differing.push(entry.name.clone());
        }
    }
    differing
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

    use super::Package;
    use crate::test_support::{emodel, prefixed};

    fn rebased_file_relative(archive_bytes: &[u8], prefix_len: usize) -> Vec<u8> {
        let mut out = prefixed(archive_bytes);
        let eocd = out
            .windows(4)
            .rposition(|w| w == b"PK\x05\x06")
            .expect("eocd");
        let count = usize::from(u16::from_le_bytes(
            out[eocd + 10..eocd + 12].try_into().unwrap(),
        ));
        let cd_off = u32::from_le_bytes(out[eocd + 16..eocd + 20].try_into().unwrap());
        let shift = u32::try_from(prefix_len).unwrap();
        let new_cd = cd_off + shift;
        out[eocd + 16..eocd + 20].copy_from_slice(&new_cd.to_le_bytes());
        let mut pos = usize::try_from(new_cd).unwrap();
        for _ in 0..count {
            assert_eq!(&out[pos..pos + 4], b"PK\x01\x02");
            let local = u32::from_le_bytes(out[pos + 42..pos + 46].try_into().unwrap());
            out[pos + 42..pos + 46].copy_from_slice(&(local + shift).to_le_bytes());
            let name_len = usize::from(u16::from_le_bytes(
                out[pos + 28..pos + 30].try_into().unwrap(),
            ));
            let extra_len = usize::from(u16::from_le_bytes(
                out[pos + 30..pos + 32].try_into().unwrap(),
            ));
            let comment_len = usize::from(u16::from_le_bytes(
                out[pos + 32..pos + 34].try_into().unwrap(),
            ));
            pos += 46 + name_len + extra_len + comment_len;
        }
        out
    }

    #[test]
    fn prefixed_packages_open_with_archive_or_file_relative_offsets() {
        let model = emodel(b"body");
        let zip = archive(&[RawEntry::stored("eModel", &model)]);
        let archive_rel = prefixed(&zip);
        let file_rel = rebased_file_relative(&zip, crate::package::ARCHIVE_PREFIX_LEN);
        for bytes in [archive_rel, file_rel] {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
            let package = Package::open(&ctx, root).unwrap();
            assert_eq!(package.prefix_bytes(), crate::package::ARCHIVE_PREFIX_LEN);
            assert_eq!(package.model(&ctx).unwrap().window(), model.as_slice());
            assert!(package.duplicate_loss().is_none());
        }
    }

    #[test]
    fn duplicate_members_charge_only_when_bytes_differ() {
        let model = emodel(b"body");
        let identical = archive(&[
            RawEntry::stored("eModel", &model),
            RawEntry::stored("allreviews.markup", b"same"),
            RawEntry::stored("allreviews.markup", b"same"),
        ]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&identical, &arena, &policy).unwrap();
        let package = Package::open(&ctx, root).unwrap();
        assert_eq!(package.member_count(), 3);
        assert!(package.duplicate_loss().is_none());

        let differing = archive(&[
            RawEntry::stored("eModel", &model),
            RawEntry::stored("allreviews.markup", b"one"),
            RawEntry::stored("allreviews.markup", b"two"),
        ]);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&differing, &arena, &policy).unwrap();
        let package = Package::open(&ctx, root).unwrap();
        assert_eq!(package.member_count(), 3);
        assert!(package.duplicate_loss().is_some());
    }

    #[test]
    fn duplicate_members_with_differing_general_flags_charge_loss() {
        let model = emodel(b"body");
        let zip = archive(&[
            RawEntry::stored("eModel", &model),
            RawEntry::stored("allreviews.markup", b"same").with_flags(0),
            RawEntry::stored("allreviews.markup", b"same").with_flags(0x0800),
        ]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).unwrap();
        let package = Package::open(&ctx, root).unwrap();
        assert!(package.duplicate_loss().is_some());
    }
}
