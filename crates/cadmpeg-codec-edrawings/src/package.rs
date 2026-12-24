// SPDX-License-Identifier: Apache-2.0
//! The eDrawings package: ZIP archives (plain or preceded by the 92-byte
//! archive prefix), member roles, repeated central names, and bare HSF model
//! streams.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{ArchiveSnapshot, EntryRecord};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ContainerKind;

use crate::detect::{has_archive_prefix, ARCHIVE_PREFIX_LEN};
use crate::loss::EdrawingsLossCode;
use crate::stream;

/// Name of the model member.
pub(crate) const MODEL_MEMBER: &str = "eModel";
/// Name of the JPEG preview image member.
const PREVIEW_JPEG_MEMBER: &str = "preview.jpg";
/// Name of the PNG preview image member.
const PREVIEW_PNG_MEMBER: &str = "preview.png";
/// Name of the scene description member.
const SCENE_MEMBER: &str = "scene.xml";
/// Name of the material table member.
const MATERIALS_MEMBER: &str = "materials.xml";
/// Name of the document property member.
const PROPERTIES_MEMBER: &str = "FileProperties.xml";
/// Name of the release-version member.
const OLE_MEMBER: &str = "OLE";
/// Name of the attachment manifest member.
const ATTACHMENTS_MEMBER: &str = "attachments.xml";
/// Name of the nested attachment archive member.
const ATTACHMENT_ARCHIVE_MEMBER: &str = "Attachments.zip";
/// Suffix of markup members.
const MARKUP_SUFFIX: &str = ".markup";
/// Directory prefix of attachment preview images.
const ATTACHMENT_PREVIEW_PREFIX_WIN: &str = "AttachmentPreviews\\";
const ATTACHMENT_PREVIEW_PREFIX_POSIX: &str = "AttachmentPreviews/";

/// The package role a member name selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemberRole {
    /// The `eModel` member.
    Model,
    /// The `preview.jpg` or `preview.png` member.
    Preview,
    /// The `scene.xml` member.
    Scene,
    /// The `materials.xml` member.
    Materials,
    /// The `FileProperties.xml` member.
    Properties,
    /// The `OLE` member.
    Ole,
    /// The `attachments.xml` manifest member.
    Attachments,
    /// The `Attachments.zip` nested archive member.
    AttachmentArchive,
    /// An attachment preview image under `AttachmentPreviews`.
    AttachmentPreview,
    /// A `*.markup` review markup member.
    Markup,
    /// Any other member.
    Other,
}

impl MemberRole {
    /// The role of the member called `name`.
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

/// Whether `name` is the model member name.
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
        if stream::has_comment(root.window()) {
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
        let differing_duplicates = differing_duplicate_names(root.window(), archive.entries());
        Ok(Self::Zip {
            root,
            archive,
            prefix_bytes,
            differing_duplicates,
        })
    }

    /// Physical container kind for inspection reports.
    pub(crate) const fn container_kind(&self) -> ContainerKind {
        match self {
            Self::Zip { .. } => ContainerKind::Zip,
            Self::RawModel { .. } => ContainerKind::Stream,
        }
    }

    /// Length of the leading archive prefix in bytes, or zero when absent.
    pub(crate) const fn prefix_bytes(&self) -> usize {
        match self {
            Self::Zip { prefix_bytes, .. } => *prefix_bytes,
            Self::RawModel { .. } => 0,
        }
    }

    /// Opens the model member.
    pub(crate) fn model(&self, ctx: &DecodeContext<'a>) -> Result<View<'a>, CodecError> {
        match self {
            Self::Zip { archive, .. } => archive.open(ctx, MODEL_MEMBER),
            Self::RawModel { model } => Ok(*model),
        }
    }

    /// Opens `materials.xml` when the package includes it.
    pub(crate) fn materials(
        &self,
        ctx: &DecodeContext<'a>,
    ) -> Result<Option<View<'a>>, CodecError> {
        match self {
            Self::Zip { archive, .. } => {
                if archive.entry(MATERIALS_MEMBER).is_none() {
                    return Ok(None);
                }
                archive.open(ctx, MATERIALS_MEMBER).map(Some)
            }
            Self::RawModel { .. } => Ok(None),
        }
    }

    /// The stored bytes of the model member, as the container frames them.
    pub(crate) fn stored_model(&self) -> Result<View<'a>, CodecError> {
        match self {
            Self::Zip { root, archive, .. } => {
                let entry = archive
                    .entry(MODEL_MEMBER)
                    .ok_or_else(|| CodecError::malformed("the archive has no eModel member"))?;
                let range = entry.stored_range()?;
                usize::try_from(range.start)
                    .ok()
                    .zip(usize::try_from(range.end).ok())
                    .and_then(|(start, end)| View::over_retained(root.window()).child(start, end))
                    .ok_or_else(|| CodecError::malformed("the eModel member escapes the package"))
            }
            Self::RawModel { model } => Ok(*model),
        }
    }

    /// The opened archive snapshot, when the package is a ZIP archive.
    pub(crate) fn archive(&self) -> Option<&ArchiveSnapshot<'a>> {
        match self {
            Self::Zip { archive, .. } => Some(archive),
            Self::RawModel { .. } => None,
        }
    }

    /// Number of members.
    pub(crate) fn member_count(&self) -> usize {
        match self {
            Self::Zip { archive, .. } => archive.entries().len(),
            Self::RawModel { .. } => 1,
        }
    }

    /// Summary entries for every member, with their package roles.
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

    /// The loss charged when the members came from local-header recovery.
    pub(crate) fn recovery_loss(&self) -> Option<LossNote> {
        match self {
            Self::Zip { archive, .. } => archive.recovery_reason().map(|reason| {
                EdrawingsLossCode::ContainerDirectoryRecovered.note(format!(
                    "the ZIP central directory is unreadable ({reason}); members were recovered \
                     from their local headers"
                ))
            }),
            Self::RawModel { .. } => None,
        }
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

fn differing_duplicate_names(root: &[u8], entries: &[EntryRecord]) -> Vec<String> {
    let mut first: BTreeMap<&str, &EntryRecord> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut differing: Vec<String> = Vec::new();
    for entry in entries {
        let Some(earlier) = first.insert(entry.name.as_str(), entry) else {
            continue;
        };
        if !entries_match(root, earlier, entry) && seen.insert(entry.name.as_str()) {
            differing.push(entry.name.clone());
        }
    }
    differing
}

fn entry_flags(root: &[u8], entry: &EntryRecord) -> Option<u16> {
    const LOCAL_HEADER_FLAGS_OFFSET: u64 = 6;
    const CENTRAL_HEADER_FLAGS_OFFSET: u64 = 8;
    let delta = if entry.is_recovered() {
        LOCAL_HEADER_FLAGS_OFFSET
    } else {
        CENTRAL_HEADER_FLAGS_OFFSET
    };
    let offset = usize::try_from(entry.declaration_range().start.checked_add(delta)?).ok()?;
    let bytes = root.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn entries_match(root: &[u8], left: &EntryRecord, right: &EntryRecord) -> bool {
    if left.compression != right.compression
        || left.encrypted != right.encrypted
        || entry_flags(root, left) != entry_flags(root, right)
        || left.crc32 != right.crc32
        || left.compressed_size != right.compressed_size
        || left.uncompressed_size != right.uncompressed_size
    {
        return false;
    }
    let (Ok(left_range), Ok(right_range)) = (left.stored_range(), right.stored_range()) else {
        return false;
    };
    if left_range == right_range {
        return true;
    }
    let stored = |range: cadmpeg_core::decode::ByteRange| -> Option<&[u8]> {
        let start = usize::try_from(range.start).ok()?;
        let end = usize::try_from(range.end).ok()?;
        root.get(start..end)
    };
    matches!((stored(left_range), stored(right_range)), (Some(a), Some(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

    use super::{MemberRole, Package};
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
    fn member_roles_follow_the_member_name() {
        for (name, role) in [
            ("eModel", MemberRole::Model),
            ("preview.jpg", MemberRole::Preview),
            ("preview.png", MemberRole::Preview),
            ("scene.xml", MemberRole::Scene),
            ("materials.xml", MemberRole::Materials),
            ("FileProperties.xml", MemberRole::Properties),
            ("OLE", MemberRole::Ole),
            ("attachments.xml", MemberRole::Attachments),
            ("Attachments.zip", MemberRole::AttachmentArchive),
            (
                "AttachmentPreviews\\item.jpg",
                MemberRole::AttachmentPreview,
            ),
            ("AttachmentPreviews/item.PNG", MemberRole::AttachmentPreview),
            ("allreviews.markup", MemberRole::Markup),
            ("emodel", MemberRole::Other),
            ("dir/eModel", MemberRole::Other),
            ("", MemberRole::Other),
        ] {
            assert_eq!(MemberRole::of(name), role, "{name}");
        }
    }

    #[test]
    fn prefixed_packages_open_with_archive_or_file_relative_offsets() {
        let model = emodel(b"body");
        let zip = archive(&[RawEntry::stored("eModel", &model)]);
        let archive_rel = prefixed(&zip);
        let file_rel = rebased_file_relative(&zip, crate::detect::ARCHIVE_PREFIX_LEN);
        for bytes in [archive_rel, file_rel] {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
            let package = Package::open(&ctx, root).unwrap();
            assert_eq!(package.prefix_bytes(), crate::detect::ARCHIVE_PREFIX_LEN);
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
    fn nested_attachment_preview_paths_are_other() {
        assert_eq!(
            MemberRole::of("AttachmentPreviews/sub/item.jpg"),
            MemberRole::Other
        );
        assert_eq!(
            MemberRole::of("AttachmentPreviews\\sub\\item.png"),
            MemberRole::Other
        );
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

    #[test]
    fn bare_hsf_stream_opens_as_raw_model() {
        let model = emodel(b"body");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&model, &arena, &policy).unwrap();
        let package = Package::open(&ctx, root).unwrap();
        assert_eq!(package.container_kind(), cadmpeg_ir::ContainerKind::Stream);
        assert_eq!(package.member_count(), 1);
        assert_eq!(package.model(&ctx).unwrap().window(), model.as_slice());
        assert_eq!(package.stored_model().unwrap().window(), model.as_slice());
    }
}
