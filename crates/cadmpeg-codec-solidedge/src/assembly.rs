// SPDX-License-Identifier: Apache-2.0
//! Assembly occurrences (`docs/formats/solidedge.md` §9): the placements of
//! the documents an assembly references.
//!
//! Each reference-class object selected by the `References Collection
//! Object` or the object-table fallback becomes one occurrence of the external
//! definition of its `CLSID_JSite` object. The collection also states the names
//! of the occurrences. The definition's path is the drive-absolute path of
//! the first file moniker of the site's link stream; CADIR states one path per
//! document, and the relative moniker is the path a reader resolves against the
//! assembly's own folder, which the decode does not know. A moniker that does
//! not read leaves the definition without a path and with `unstated: members`. An
//! occurrence that does not
//! read adds `assembly.occurrence-unread`, a site whose link does not read adds
//! `assembly.reference-unread`. The occurrence structure list (§9.4) states
//! each occurrence's display state and suppression: an occurrence it does not
//! list is suppressed, and a listed occurrence is hidden where its flags say
//! so. Without the list, `IOT/Default` (§9.12) can state visibility. A document
//! without either readable stream states neither and adds
//! `assembly.visibility-unread` once. The state word states whether the
//! occurrence is grounded, so it states no suppression; the ground relations of
//! the document (`relations`) agree with it. A value that §9.2 does not give
//! adds `assembly.grounding-unread`. A space map or
//! type table stream that does not open adds `assembly.storage-unread`. A
//! document with no references collection adds nothing.
//!
//! Stored lengths are metres and CADIR states millimetres. The stored rotation
//! `R` maps a row vector `p` to `p R + t`; CADIR applies a transform to a
//! column vector, so its linear rows are the columns of `R`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod attachments;
mod mirror;
mod pattern;
mod visibility;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

use crate::container::DocStreams;
use crate::layout::{
    assembly_reference, assembly_reference_early_tail, assembly_reference_middle_tail,
    file_moniker, file_moniker_extension, link_stream_header, occurrence_structure_head,
    occurrence_structure_header, occurrence_structure_placement, occurrence_structure_property,
};
use crate::loss::SolidEdgeLossCode;
use crate::placement::placement;
use crate::psm::{Cluster, ClusterMapError, TypeTable};

mod relations;

const COLLECTION_CLASS: &str = "References Collection Object";
pub(crate) const REFERENCE_CLASSES: [&str; 2] = ["CLSID_JAsmReference", "JAsmReference"];
pub(crate) const SITE_CLASSES: [&str; 2] = ["CLSID_JSite", "JSite"];
/// The up-level counts of the absolute and the relative moniker (§9.3).
const ABSOLUTE_UP_LEVEL: u16 = 0;
const RELATIVE_UP_LEVEL: u16 = 1;
/// The word that follows a moniker path (§9.3).
const PATH_END: u16 = 0xFFFF;
/// The stream that lists the hidden occurrences (§9.12).
const VISIBILITY_STREAM: &str = "IOT/Default";

/// The word that follows `PATH_END` and precedes the Unicode extension (§9.3).
const MONIKER_VERSION: u16 = 0xDEAD;
/// Bytes of the Unicode extension counted by its size word besides the path:
/// the byte count and the key value (§9.3).
const EXTENSION_FIXED: usize = 6;
/// The stream that lists the occurrences of an assembly (§9.4).
const STRUCTURE_STREAM: &str = "Preview/Structure/IOT";
/// The flag of a structure item that marks a hidden occurrence (§9.4).
const HIDDEN_FLAG: u32 = 0x2;
/// The flag that marks a structure item as a node (§9.4).
const NODE_FLAG: u32 = 0x8000_0000;
/// The flag of a structure entry that marks a placement block (§9.4).
const PLACEMENT_FLAG: u32 = 0x8000;
/// The first two words of a placement block (§9.4).
const PLACEMENT_HEAD: [u32; 2] = [1, 1];
/// The flag of a structure entry that marks one word before the placement
/// block (§9.4).
const EXTRA_WORD_FLAG: u32 = 0x8_0000;
/// The bit of a structure item's detail word that marks a property list after
/// the item's head (§9.4).
const PROPERTY_LIST_FLAG: u32 = 0x1_0000;
/// The bit of a leaf structure entry's detail word that marks two trailing
/// words after the 12-byte head (§9.4).
const EXTRA_WORDS_FLAG: u32 = 0x0040_0000;
/// The state word of a grounded occurrence (§9.2).
const STATE_GROUNDED: u32 = 2;
/// The state words of an occurrence that is not grounded (§9.2).
const STATES_FREE: [u32; 2] = [1, 4];

pub(crate) fn occurrence_id(object: u32) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "occurrence"),
        object,
    )
}

fn site_definition(site: u32) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "external-document"),
        site,
    )
}

/// The external definitions of the documents that site objects name, one for
/// each site.
pub(crate) struct SiteDocuments {
    /// Whether the document of each definition reads.
    known: BTreeMap<ProductDefinitionId, bool>,
    /// The `Attachments` table once it was asked for. It is empty when the
    /// stream is absent or does not read.
    attachments: Option<attachments::Attachments>,
}

impl SiteDocuments {
    pub(crate) fn of(ir: &CadIr) -> Self {
        let definitions = ir.model.product_definitions.iter();
        Self {
            known: definitions
                .map(|definition| (definition.id.clone(), definition.unstated.is_none()))
                .collect(),
            attachments: None,
        }
    }

    /// The definition of the document that site object `site` names, and
    /// whether a path of it reads (§9.3). The first request adds the definition
    /// to the model. A path that may be the short form adds a loss.
    pub(crate) fn definition<'a>(
        &mut self,
        ctx: &DecodeContext<'a>,
        streams: &DocStreams<'_, 'a>,
        site: u32,
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<(ProductDefinitionId, bool), CodecError> {
        let id = site_definition(site);
        if let Some(read) = self.known.get(&id) {
            return Ok((id, *read));
        }
        ctx.charge_entities(1, "project Solid Edge referenced document")?;
        let link = streams
            .read(ctx, &format!("JSite{site}/\u{1}Ole"))?
            .and_then(|link| link_path(link.window()));
        if link.as_ref().is_some_and(|link| link.short_assumed) {
            losses.push(short_path_loss(site));
        }
        let path = match link {
            Some(link) => Some(link.path),
            None => self.attached_path(ctx, streams, site)?,
        };
        let read = path.is_some();
        ir.model
            .product_definitions
            .push(external_document(site, path));
        self.known.insert(id.clone(), read);
        Ok((id, read))
    }

    /// The path that the `Attachments` stream states for `site`.
    fn attached_path<'a>(
        &mut self,
        ctx: &DecodeContext<'a>,
        streams: &DocStreams<'_, 'a>,
        site: u32,
    ) -> Result<Option<NonBlankString>, CodecError> {
        if self.attachments.is_none() {
            let stream = streams.read(ctx, attachments::STREAM)?;
            let table = stream.and_then(|view| attachments::read(view.window()));
            self.attachments = Some(table.unwrap_or_default());
        }
        let table = self.attachments.as_ref();
        Ok(table.and_then(|table| table.path(site)).cloned())
    }
}

/// Marks the root definition and its scope for an occurrence that is left out.
fn mark_missing_occurrence(root: &ProductDefinitionId, ir: &mut CadIr) {
    ir.scope_entry(root).unstated = Some(Unstated::Members);
    let mut definitions = ir.model.product_definitions.iter_mut();
    if let Some(definition) = definitions.find(|definition| definition.id == *root) {
        definition.unstated = Some(Unstated::Members);
    }
}

fn external_document(site: u32, path: Option<NonBlankString>) -> ProductDefinition {
    let unstated = path.is_none().then_some(Unstated::Members);
    let mut definition = ProductDefinition::new(
        site_definition(site),
        Storage::External(ExternalDocument {
            path,
            ..ExternalDocument::default()
        }),
    );
    definition.unstated = unstated;
    definition
}

fn listing<'a>(cluster: &Cluster<'a>, types: &TypeTable) -> Option<crate::collection::Listing<'a>> {
    cluster
        .objects()
        .find(|object| types.class_name(object.form, object.flags) == Some(COLLECTION_CLASS))
        .map(|object| crate::collection::listing(object.bytes))
}

fn occurrence_name(object: u32, text: &[u8], losses: &mut Vec<LossNote>) -> Option<String> {
    if !text.is_ascii() {
        losses.push(
            SolidEdgeLossCode::AssemblyOccurrenceNameUnread.note(format!(
                "the name of occurrence object {object:#x} is not ASCII and its code page is not \
             known; the occurrence states no name"
            )),
        );
        return None;
    }
    NonBlankString::new(String::from_utf8_lossy(text)).map(|name| name.as_str().to_owned())
}

/// The offsets of an occurrence tail (§9.2).
struct Tail {
    site: usize,
    rotation: usize,
    translation: usize,
    unit: usize,
    shift: usize,
}

/// The tails that precede the one of [`assembly_reference`], in reading order.
const SHIFTED_TAILS: [Tail; 2] = [
    Tail {
        site: assembly_reference_middle_tail::SITE,
        rotation: assembly_reference_middle_tail::ROTATION,
        translation: assembly_reference_middle_tail::TRANSLATION,
        unit: assembly_reference_middle_tail::UNIT,
        shift: assembly_reference::SITE - assembly_reference_middle_tail::SITE,
    },
    Tail {
        site: assembly_reference_early_tail::SITE,
        rotation: assembly_reference_early_tail::ROTATION,
        translation: assembly_reference_early_tail::TRANSLATION,
        unit: assembly_reference_early_tail::UNIT,
        shift: assembly_reference::SITE - assembly_reference_early_tail::SITE,
    },
];

struct Stored {
    site: u32,
    /// The bytes by which the tail precedes that of [`assembly_reference`].
    tail_shift: Option<usize>,
    grounded: Option<bool>,
    transform: Result<Transform, String>,
}

fn read_occurrence(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Result<Stored, String> {
    let object = cluster
        .object(id)
        .ok_or_else(|| "the object is not in the cluster".to_owned())?;
    match types.class_name(object.form, object.flags) {
        Some(name) if REFERENCE_CLASSES.contains(&name) => {}
        Some(other) => return Err(format!("the object is of class {other}")),
        None => return Err("the object has no class".into()),
    }
    let bytes = object.bytes;
    if bytes.len() < assembly_reference_early_tail::LEN {
        return Err(format!(
            "the object has {} bytes, fewer than the {} of an occurrence",
            bytes.len(),
            assembly_reference_early_tail::LEN
        ));
    }
    let site = View::u32_le_at(bytes, assembly_reference::SITE)
        .ok_or_else(|| "the site identifier is unreadable".to_owned())?;
    let site_check = |site| {
        cluster
            .object_of_classes(types, site, &SITE_CLASSES)
            .map(|_| ())
            .ok_or_else(|| format!("the object {site:#x} is not a site of the cluster"))
    };
    let (site, transform, tail_shift) = match site_check(site) {
        Ok(()) => (
            site,
            placement(
                bytes,
                assembly_reference::ROTATION,
                assembly_reference::TRANSLATION,
                assembly_reference::UNIT,
            ),
            None,
        ),
        Err(reason) => SHIFTED_TAILS
            .iter()
            .find_map(|tail| {
                let site = View::u32_le_at(bytes, tail.site)?;
                site_check(site).ok()?;
                let transform = placement(bytes, tail.rotation, tail.translation, tail.unit);
                transform
                    .is_ok()
                    .then_some((site, transform, Some(tail.shift)))
            })
            .ok_or(reason)?,
    };
    let grounded = match View::u32_le_at(bytes, assembly_reference::STATE) {
        Some(STATE_GROUNDED) => Some(true),
        Some(state) if STATES_FREE.contains(&state) => Some(false),
        _ => None,
    };
    Ok(Stored {
        site,
        tail_shift,
        grounded,
        transform,
    })
}

/// A parsed file-moniker path and the offset immediately after it (§9.3).
pub(super) struct MonikerPath {
    pub(super) path: NonBlankString,
    pub(super) end: usize,
    /// Whether the `0xDEAD` Unicode extension did not read and the ANSI path
    /// was kept as a fallback that may be the short (8.3) form.
    pub(super) short_assumed: bool,
}

/// A referenced document path read from a site's link stream (§9.3).
#[derive(Debug, PartialEq, Eq)]
struct LinkPath {
    path: NonBlankString,
    /// Whether the `0xDEAD` Unicode extension did not read and the ANSI path
    /// was kept as a fallback that may be the short (8.3) form.
    short_assumed: bool,
}

/// Loss note charged when a site's link stream falls back to its ANSI path
/// because its Unicode extension does not read (§9.3).
fn short_path_loss(site: u32) -> LossNote {
    SolidEdgeLossCode::AssemblyReferenceUnread.note(format!(
        "the Unicode path extension of site object {site:#x} does not read; its ANSI path is \
         kept and may be the short form"
    ))
}

/// The path of the file moniker at `at` in `bytes`, and the offset after it.
/// When `relative` is true, any up-level count at least `RELATIVE_UP_LEVEL`
/// matches; otherwise it must be `ABSOLUTE_UP_LEVEL`. For UNC paths, the end
/// word may be a byte offset strictly below the ANSI path byte count instead
/// of `PATH_END`. Non-ASCII ANSI paths succeed only when a valid UTF-16LE
/// Unicode extension follows. When a `0xDEAD` extension does not read and the
/// ANSI path is valid ASCII, the ANSI path is returned with `end` directly
/// after the end word and `short_assumed` set.
pub(super) fn moniker(bytes: &[u8], at: usize, relative: bool) -> Option<MonikerPath> {
    let end_of_clsid = at.checked_add(file_moniker::CLSID_VALUE.len())?;
    if bytes.get(at..end_of_clsid)? != file_moniker::CLSID_VALUE {
        return None;
    }
    let up = View::u16_le_at(bytes, at.checked_add(file_moniker::UP_LEVEL)?)?;
    let up_ok = if relative {
        up >= RELATIVE_UP_LEVEL
    } else {
        up == ABSOLUTE_UP_LEVEL
    };
    if !up_ok {
        return None;
    }
    let (text, end) = crate::counted_span(bytes, at.checked_add(file_moniker::PATH_LEN)?, 1)?;
    let length = text.len();
    let (terminator, text) = text.split_last()?;
    if *terminator != 0 || text.contains(&0) {
        return None;
    }
    let end_word = View::u16_le_at(bytes, end)?;
    let unc_end_word = text.starts_with(b"\\\\") && end_word > 0 && usize::from(end_word) < length;
    if end_word != PATH_END && !unc_end_word {
        return None;
    }
    let after = end.checked_add(2)?;
    let ascii_path = || {
        text.is_ascii()
            .then(|| String::from_utf8(text.to_vec()).ok())
            .flatten()
            .and_then(NonBlankString::new)
    };
    if View::u16_le_at(bytes, after) == Some(MONIKER_VERSION) {
        let extension = (|| {
            let base = after.checked_add(2)?;
            let size = View::u32_le_at(bytes, base.checked_add(file_moniker_extension::SIZE)?)?;
            if size == 0 {
                let next = base.checked_add(file_moniker_extension::PATH_BYTES)?;
                if next <= bytes.len() {
                    return Some(MonikerPath {
                        path: ascii_path()?,
                        end: next,
                        short_assumed: false,
                    });
                }
                return None;
            }
            let (path, end) = unicode_path(bytes, after)?;
            Some(MonikerPath {
                path,
                end,
                short_assumed: false,
            })
        })();
        if extension.is_some() {
            return extension;
        }
        return Some(MonikerPath {
            path: ascii_path()?,
            end: after,
            short_assumed: true,
        });
    }
    Some(MonikerPath {
        path: ascii_path()?,
        end: after,
        short_assumed: false,
    })
}

/// The Unicode path of the extension that follows the word at `at`, and the
/// offset after the extension (§9.3). `None` where the word is not `0xDEAD`,
/// the moniker stores no Unicode path, or the extension does not read.
fn unicode_path(bytes: &[u8], at: usize) -> Option<(NonBlankString, usize)> {
    if View::u16_le_at(bytes, at)? != MONIKER_VERSION {
        return None;
    }
    let base = at.checked_add(2)?;
    let size = usize::try_from(View::u32_le_at(
        bytes,
        base.checked_add(file_moniker_extension::SIZE)?,
    )?)
    .ok()?;
    let count_at = base.checked_add(file_moniker_extension::PATH_BYTES)?;
    let start = base.checked_add(file_moniker_extension::LEN)?;
    let (text, end) = crate::counted_utf16_bytes(bytes, count_at, start)?;
    if size != end.checked_sub(start)?.checked_add(EXTENSION_FIXED)? {
        return None;
    }
    let text = text.trim_end_matches('\0');
    if text.contains('\0') {
        return None;
    }
    let path = NonBlankString::new(text)?;
    Some((path, end))
}

fn link_path(bytes: &[u8]) -> Option<LinkPath> {
    let from = match moniker(bytes, link_stream_header::LEN, false) {
        Some(found) => {
            return Some(LinkPath {
                path: found.path,
                short_assumed: found.short_assumed,
            });
        }
        None => link_stream_header::LEN.checked_add(file_moniker::CLSID_VALUE.len())?,
    };
    let found = bytes
        .get(from..)?
        .windows(file_moniker::CLSID_VALUE.len())
        .position(|window| window == file_moniker::CLSID_VALUE)?;
    let relative = moniker(bytes, from.checked_add(found)?, true)?;
    Some(LinkPath {
        path: relative.path,
        short_assumed: relative.short_assumed,
    })
}

type StructureItem = (u32, u32);

pub(super) fn push_timeline_container(
    ir: &mut CadIr,
    root: &ProductDefinitionId,
    key: IdentityKey,
    features: Vec<Feature>,
) {
    let id = ContainerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "container"),
        key,
    ));
    ir.add_scope_timeline(root, id, features, Vec::new(), None);
}

/// The offset after the words and the placement block that follow the head of
/// a structure entry at `at` (§9.4), or `None` where they do not read.
fn structure_entry_end(bytes: &[u8], at: usize, flags: u32, detail: u32) -> Option<usize> {
    let mut end = at;
    if detail & EXTRA_WORDS_FLAG != 0 {
        end = end.checked_add(8)?;
    }
    if flags & EXTRA_WORD_FLAG != 0 {
        end = end.checked_add(4)?;
    }
    if flags & PLACEMENT_FLAG != 0 {
        let head = [
            View::u32_le_at(bytes, end)?,
            View::u32_le_at(bytes, end.checked_add(4)?)?,
        ];
        if head != PLACEMENT_HEAD {
            return None;
        }
        end = end.checked_add(occurrence_structure_placement::LEN)?;
    }
    (end <= bytes.len()).then_some(end)
}

/// The item at `at` in `bytes` and the offset after it (§9.4), or `None` where
/// it does not parse. The head `occurrence_structure_head` is followed by the
/// data of `structure_entry_end` on an entry, by the property list where the
/// detail word has `PROPERTY_LIST_FLAG`, and by a `u32` member count and the
/// members on a node. Every object the items state is
/// appended to `objects`, the item's own first. A node nests one level of the
/// session's recursion depth.
fn structure_item(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    at: usize,
    objects: &mut Vec<StructureItem>,
) -> Result<Option<usize>, CodecError> {
    let Some(first) = View::u32_le_at(bytes, at) else {
        return Ok(None);
    };
    let leaf = first & NODE_FLAG == 0;
    let (Some(detail), Some(object), Some(mut next)) = (
        at.checked_add(occurrence_structure_head::DETAIL),
        at.checked_add(occurrence_structure_head::OBJECT),
        at.checked_add(occurrence_structure_head::LEN),
    ) else {
        return Ok(None);
    };
    let (Some(detail), Some(object)) = (
        View::u32_le_at(bytes, detail),
        View::u32_le_at(bytes, object),
    ) else {
        return Ok(None);
    };
    if leaf {
        let Some(end) = structure_entry_end(bytes, next, first, detail) else {
            return Ok(None);
        };
        next = end;
    }
    if detail & PROPERTY_LIST_FLAG != 0 {
        let Some((_, end)) = crate::counted_span(bytes, next, occurrence_structure_property::LEN)
        else {
            return Ok(None);
        };
        next = end;
    }
    objects.push((object, first));
    if leaf {
        return Ok(Some(next));
    }
    let _depth = ctx.enter_nested("Solid Edge occurrence structure nesting")?;
    let Some(members) = View::u32_le_at(bytes, next).and_then(|count| usize::try_from(count).ok())
    else {
        return Ok(None);
    };
    let Some(mut next) = next.checked_add(4) else {
        return Ok(None);
    };
    let room = bytes
        .len()
        .checked_sub(next)
        .and_then(|rest| rest.checked_div(occurrence_structure_head::LEN));
    if room.is_none_or(|room| members > room) {
        return Ok(None);
    }
    let mut nested = Vec::new();
    for _ in 0..members {
        match structure_item(ctx, bytes, next, &mut nested)? {
            Some(end) => next = end,
            None => return Ok(None),
        }
    }
    Ok(Some(next))
}

/// The flags of each top-level item of an occurrence structure list (§9.4) by
/// occurrence object, or `None` where the stream does not parse to its end for
/// its stated count or states an object twice.
fn structure_flags(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<BTreeMap<u32, u32>>, CodecError> {
    let Some(count) = View::u32_le_at(bytes, occurrence_structure_header::COUNT)
        .and_then(|count| usize::try_from(count).ok())
    else {
        return Ok(None);
    };
    let mut at = occurrence_structure_header::LEN;
    let room = bytes
        .len()
        .checked_sub(at)
        .and_then(|rest| rest.checked_div(occurrence_structure_head::LEN));
    if room.is_none_or(|room| count > room) {
        return Ok(None);
    }
    let mut flags = BTreeMap::new();
    for _ in 0..count {
        let mut item = Vec::new();
        let Some(end) = structure_item(ctx, bytes, at, &mut item)? else {
            return Ok(None);
        };
        at = end;
        let Some(&(object, entry)) = item.first() else {
            return Ok(None);
        };
        if flags.insert(object, entry).is_some() {
            return Ok(None);
        }
    }
    Ok((at == bytes.len()).then_some(flags))
}

fn hidden_occurrences<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &DocStreams<'_, 'a>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<BTreeSet<u32>>, CodecError> {
    let Some(view) = snapshot.read(ctx, VISIBILITY_STREAM)? else {
        return Ok(None);
    };
    let Some(visibility) = visibility::read(ctx, view.window())? else {
        return Ok(None);
    };
    if let Some(form) = visibility.assumed_form {
        losses.push(
            SolidEdgeLossCode::AssemblyVisibilityFormAssumed.note(format!(
            "the visibility stream has form {form}; its hidden flag is read as the flag of form 2"
        )),
        );
    }
    Ok(Some(visibility.hidden))
}

pub(crate) fn cluster_unread(
    snapshot: &DocStreams<'_, '_>,
    reason: &str,
    losses: &mut Vec<LossNote>,
) {
    let storage_sites = snapshot.site_storages();
    if storage_sites > 0 {
        losses.push(SolidEdgeLossCode::AssemblyOccurrenceUnread.note(format!(
            "{reason}; {storage_sites} JSite storage(s) hold references; no occurrences are transferred"
        )));
    }
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    snapshot: &DocStreams<'_, '_>,
    psm: Result<(&Cluster<'_>, &TypeTable), &ClusterMapError>,
    root: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<cadmpeg_ir::unknown::part::GivenUpPart>, CodecError> {
    let mut given_up = Vec::new();
    let storage_sites = snapshot.site_storages();
    let unread =
        |losses: &mut Vec<LossNote>, reason: &str| cluster_unread(snapshot, reason, losses);
    let (cluster, types) = match psm {
        Ok(psm) => psm,
        Err(ClusterMapError::Read(reason)) => {
            losses.push(
                SolidEdgeLossCode::AssemblyStorageUnread
                    .note(format!("{reason}; occurrences are not transferred")),
            );
            return Ok(given_up);
        }
        Err(ClusterMapError::Invalid(reason)) => {
            unread(losses, reason);
            return Ok(given_up);
        }
    };
    let sites = cluster
        .objects()
        .filter(|object| {
            types
                .class_name(object.form, object.flags)
                .is_some_and(|name| SITE_CLASSES.contains(&name))
        })
        .count();
    let listing = listing(cluster, types);
    let has_reference_objects = (sites > 0 || storage_sites > 0)
        && listing.is_none()
        && cluster.objects().any(|object| {
            types
                .class_name(object.form, object.flags)
                .is_some_and(|name| REFERENCE_CLASSES.contains(&name))
        });
    if (sites > 0 || storage_sites > 0)
        && (listing.is_some() || has_reference_objects)
        && listing.as_ref().is_none_or(|listing| listing.declared == 0)
    {
        losses.push(SolidEdgeLossCode::AssemblyOccurrenceUnread.note(format!(
            "the cluster holds {sites} site object(s), but the references collection states no \
             occurrences or does not read; no occurrences are transferred"
        )));
        mark_missing_occurrence(root, ir);
    }
    let Some(listing) = listing else {
        snapshot.charge_mismatch(&[], losses);
        return Ok(given_up);
    };
    if let Some(form) = listing.assumed_form {
        losses.push(
            SolidEdgeLossCode::AssemblyCollectionFormAssumed.note(format!(
                "the references collection has form {form}; its entries are read as the entries \
                 of form 3"
            )),
        );
    }
    let use_collection = listing.entries.len() == listing.declared
        && listing.entries.iter().all(|entry| {
            cluster
                .object_of_classes(types, entry.object, &REFERENCE_CLASSES)
                .is_some()
        });
    let mut names = BTreeMap::new();
    for entry in &listing.entries {
        names.entry(entry.object).or_insert(entry.text);
    }
    let ids: Vec<u32> = if use_collection {
        listing.entries.iter().map(|entry| entry.object).collect()
    } else {
        losses.push(SolidEdgeLossCode::AssemblyOccurrenceOrderAssumed.note(
            "the collection identifiers do not all resolve to reference objects; all reference \
             objects are read as occurrences in object-table order",
        ));
        cluster
            .objects()
            .filter(|object| {
                types
                    .class_name(object.form, object.flags)
                    .is_some_and(|name| REFERENCE_CLASSES.contains(&name))
            })
            .map(|object| object.id)
            .collect()
    };
    snapshot.charge_mismatch(&ids, losses);
    let mut documents = SiteDocuments::of(ir);
    let mut unread_sites = BTreeSet::new();
    let mut placed = BTreeSet::new();
    let mut occurrences = Vec::new();
    let mut placements = relations::Placements::new();
    let mut occurrence_designs = BTreeMap::new();
    for id in ids.into_iter().filter(|id| snapshot.lists(*id)) {
        if !placed.insert(id) {
            losses.push(SolidEdgeLossCode::AssemblyOccurrenceUnread.note(format!(
                "occurrence object {id:#x} is listed twice; the second entry is not transferred"
            )));
            continue;
        }
        let stored = match read_occurrence(cluster, types, id) {
            Ok(stored) => stored,
            Err(reason) => {
                losses.push(SolidEdgeLossCode::AssemblyOccurrenceUnread.note(format!(
                    "occurrence object {id:#x} does not read: {reason}; it is not transferred"
                )));
                mark_missing_occurrence(root, ir);
                continue;
            }
        };
        if let Some(shift) = stored.tail_shift {
            losses.push(SolidEdgeLossCode::AssemblyReferenceTailShifted.note(format!(
                "occurrence object {id:#x} uses the tail {shift} bytes earlier; its site and placement select this layout"
            )));
        }
        occurrence_designs.insert(
            occurrence_id(id),
            OccurrenceDesign {
                grounded: stored.grounded,
                ..OccurrenceDesign::default()
            },
        );
        ctx.charge_entities(1, "project Solid Edge occurrence")?;
        let (prototype, read) = documents.definition(ctx, snapshot, stored.site, ir, losses)?;
        if !read && unread_sites.insert(stored.site) {
            losses.push(SolidEdgeLossCode::AssemblyReferenceUnread.note(format!(
                "the link of site object {:#x} does not read; its occurrences are kept without a \
                 document path",
                stored.site
            )));
        }
        let transform = stored.transform.as_ref().ok().copied();
        let mut occurrence = Occurrence::new(occurrence_id(id), prototype, transform);
        placements.insert(
            id,
            relations::Placed {
                occurrence: occurrence_id(id),
                site: stored.site,
                transform: stored.transform,
                grounded: stored.grounded,
            },
        );
        occurrence.name = names
            .get(&id)
            .and_then(|text| occurrence_name(id, text, losses));
        occurrences.push((id, occurrence));
    }
    if occurrences.is_empty() {
        return Ok(given_up);
    }
    let has_structure = snapshot.stream(STRUCTURE_STREAM).is_some();
    let structure = match ctx.run_part(|| match snapshot.read(ctx, STRUCTURE_STREAM)? {
        Some(view) => structure_flags(ctx, view.window()),
        None => Ok(None),
    })? {
        Ok(flags) => flags,
        Err(error) => {
            let cause = match error {
                CodecError::NotImplemented(_) | CodecError::ResourceLimit(_) => {
                    cadmpeg_ir::unknown::part::Cause::Undecoded
                }
                _ => cadmpeg_ir::unknown::part::Cause::Unreadable,
            };
            let part = cadmpeg_ir::unknown::part::Part::at(
                "solidedge",
                "assembly-structure",
                0,
                &[],
                [ArenaClass::Model],
            )
            .in_stream(cadmpeg_ir::stream_name!("solidedge:").with_suffix(STRUCTURE_STREAM))
            .digest_only();
            given_up.push(cadmpeg_ir::unknown::part::DecodeParts::give_up_part(
                ctx, part, cause, error,
            )?);
            None
        }
    };
    let hidden = if structure.is_none() {
        match ctx.run_part(|| hidden_occurrences(ctx, snapshot, losses))? {
            Ok(hidden) => hidden,
            Err(error) => {
                let cause = match error {
                    CodecError::NotImplemented(_) | CodecError::ResourceLimit(_) => {
                        cadmpeg_ir::unknown::part::Cause::Undecoded
                    }
                    _ => cadmpeg_ir::unknown::part::Cause::Unreadable,
                };
                let part = cadmpeg_ir::unknown::part::Part::at(
                    "solidedge",
                    "assembly-visibility",
                    0,
                    &[],
                    [ArenaClass::Model],
                )
                .in_stream(cadmpeg_ir::stream_name!("solidedge:").with_suffix(VISIBILITY_STREAM))
                .digest_only();
                given_up.push(cadmpeg_ir::unknown::part::DecodeParts::give_up_part(
                    ctx, part, cause, error,
                )?);
                None
            }
        }
    } else {
        None
    };
    match (&structure, hidden) {
        (Some(flags), _) => {
            for (id, occurrence) in &mut occurrences {
                let entry = flags.get(id);
                occurrence.suppressed = Some(entry.is_none());
                occurrence.visible = entry.map(|bits| bits & HIDDEN_FLAG == 0);
            }
        }
        (None, Some(hidden)) => {
            if has_structure {
                losses.push(SolidEdgeLossCode::AssemblyVisibilityUnread.note(
                    "the occurrence structure list does not read; occurrence visibility comes \
                     from IOT/Default and suppression is not stated",
                ));
            }
            for (id, occurrence) in &mut occurrences {
                occurrence.visible = Some(!hidden.contains(id));
            }
        }
        (None, None) => {
            let list = if has_structure {
                "the occurrence structure list does not read"
            } else {
                "the document has no occurrence structure list"
            };
            losses.push(SolidEdgeLossCode::AssemblyVisibilityUnread.note(format!(
                "{list}; the occurrences state no suppression or visibility"
            )));
        }
    }
    for (id, occurrence) in &mut occurrences {
        if snapshot.excludes(*id) {
            occurrence.suppressed = Some(true);
        }
    }
    let stated: BTreeMap<u32, OccurrenceId> = occurrences
        .iter()
        .map(|(id, occurrence)| (*id, occurrence.id.clone()))
        .collect();
    let occurrences: Vec<Occurrence> = occurrences
        .into_iter()
        .map(|(_, occurrence)| occurrence)
        .collect();
    let external_docs: BTreeSet<&ProductDefinitionId> = occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect();
    let occurrence_count = occurrences.len();
    losses.push(
        SolidEdgeLossCode::AssemblyComponentsExternal
            .note(format!(
                "{occurrence_count} occurrence(s) reference {} external document(s) that are not opened",
                external_docs.len()
            ))
            .with_count(cadmpeg_core::decode::u64_from_index(occurrence_count)),
    );
    if let Some(owner) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == *root)
    {
        owner
            .occurrences
            .extend(occurrences.iter().map(|occurrence| occurrence.id.clone()));
    }
    if !occurrence_designs.is_empty() {
        ir.scope_entry(root).occurrences.extend(occurrence_designs);
    }
    ir.model.occurrences.extend(occurrences);
    pattern::project(cluster, types, &stated, root, ir, losses);
    let mirrored_copies = mirror::project(cluster, types, &placements, root, ir);
    relations::project(
        ctx,
        token,
        (cluster, types),
        (&placements, &mirrored_copies),
        root,
        ir,
        losses,
    )?;
    Ok(given_up)
}

#[cfg(test)]
mod tests;
