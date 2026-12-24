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
//! not read leaves the definition without a path. An occurrence that does not
//! read adds `assembly.occurrence-unread`, a site whose link does not read adds
//! `assembly.reference-unread`. The occurrence structure list (§9.4) states
//! each occurrence's display state and suppression: an occurrence it does not
//! list is suppressed, and a listed occurrence is hidden where its flags say
//! so. Without the list, `IOT/Default` (§9.12) can state visibility. A document
//! without either readable stream states neither and adds
//! `assembly.visibility-unread` once. The state word states whether the
//! occurrence is grounded, so it states no suppression; the relations of the
//! document (`relations`) state the grounded joints and agree with it. A value
//! that §9.2 does not give adds `assembly.grounding-unread`. A space map or
//! type table stream that does not open adds `assembly.storage-unread`. A
//! document with no references collection adds nothing.
//!
//! Stored lengths are metres and CADIR states millimetres. The stored rotation
//! `R` maps a row vector `p` to `p R + t`; CADIR applies a transform to a
//! column vector, so its linear rows are the columns of `R`.

mod attachments;
pub(crate) mod collection;
mod pattern;
mod visibility;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::container::DocStreams;
use crate::extents::MM_PER_M;
use crate::layout::{
    assembly_reference, assembly_reference_early_tail, file_moniker, file_moniker_extension,
    link_stream_header, occurrence_structure_entry, occurrence_structure_header,
    occurrence_structure_node, occurrence_structure_property,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, ClusterMapError, TypeTable};

mod relations;

/// The class of the object that lists the occurrences.
const COLLECTION_CLASS: &str = "References Collection Object";
/// The class of an occurrence.
pub(crate) const REFERENCE_CLASSES: [&str; 2] = ["CLSID_JAsmReference", "JAsmReference"];
/// The class of a referenced document's site.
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
/// The flag of a structure entry that marks a hidden occurrence (§9.4).
const HIDDEN_FLAG: u32 = 0x2;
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

/// Largest [`Transform::rigid_deviation`] of a stored rotation.
const EPS_ORTHO: f64 = 1e-6;
/// Largest deviation of the stored trailing word from `1`.
const EPS_UNIT: f64 = 1e-9;

pub(crate) fn occurrence_id(object: u32) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "occurrence"),
        object,
    )
}

pub(crate) fn site_definition(site: u32) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "external-document"),
        site,
    )
}

/// The listing of the first references collection of `cluster`, or `None`
/// where the cluster holds none.
fn listing<'a>(cluster: &Cluster<'a>, types: &TypeTable) -> Option<collection::Listing<'a>> {
    cluster
        .objects()
        .find(|object| types.class_name(object.form, object.flags) == Some(COLLECTION_CLASS))
        .map(|object| collection::listing(object.bytes))
}

/// The occurrence name that the entry text `text` of `object` states. A text
/// that is not ASCII has no known code page and adds a loss.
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

/// One occurrence as stored.
struct Stored {
    site: u32,
    shifted_tail: bool,
    /// Whether the state word says the occurrence is grounded.
    grounded: Option<bool>,
    /// The placement, or the reason it is not stated.
    transform: Result<Transform, String>,
}

/// The matrix whose rotation, translation in metres and unit value are at the
/// given offsets of `bytes`. Its linear part is as stored.
fn stored_matrix(
    bytes: &[u8],
    rotation: usize,
    translation: usize,
    unit: usize,
) -> Result<Transform, String> {
    let (Some(r), Some(t), Some([unit])) = (
        View::finite_f64s_le_at::<9>(bytes, rotation),
        View::finite_f64s_le_at::<3>(bytes, translation),
        View::finite_f64s_le_at::<1>(bytes, unit),
    ) else {
        return Err("the rotation or translation holds a value that is not finite".into());
    };
    if (unit - 1.0).abs() > EPS_UNIT {
        return Err("the word after the translation is not 1".into());
    }
    // CADIR rows are the columns of the stored rotation (§9.2).
    let rows = std::array::from_fn(|j| [r[j], r[3 + j], r[6 + j], t[j] * MM_PER_M]);
    Transform::affine(rows).ok_or_else(|| "the placement is not finite".into())
}

/// The rigid placement that a stored matrix states.
pub(super) fn rigid(stored: Transform) -> Option<Transform> {
    stored.nearest_rigid(EPS_ORTHO).map(Transform::from)
}

/// The placement whose rotation, translation in metres and unit value are at
/// the given offsets of `bytes`.
pub(crate) fn placement(
    bytes: &[u8],
    rotation: usize,
    translation: usize,
    unit: usize,
) -> Result<Transform, String> {
    rigid(stored_matrix(bytes, rotation, translation, unit)?)
        .ok_or_else(|| "the rotation is not orthonormal with determinant +1".into())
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
        let object = cluster
            .object(site)
            .ok_or_else(|| format!("the site object {site:#x} is not in the cluster"))?;
        if types
            .class_name(object.form, object.flags)
            .is_some_and(|name| SITE_CLASSES.contains(&name))
        {
            Ok(())
        } else {
            Err(format!("the object {site:#x} is not a site"))
        }
    };
    let (site, transform, shifted_tail) = match site_check(site) {
        Ok(()) => (
            site,
            placement(
                bytes,
                assembly_reference::ROTATION,
                assembly_reference::TRANSLATION,
                assembly_reference::UNIT,
            ),
            false,
        ),
        Err(reason) => {
            let early_site = View::u32_le_at(bytes, assembly_reference_early_tail::SITE)
                .filter(|site| site_check(*site).is_ok());
            let early_transform = placement(
                bytes,
                assembly_reference_early_tail::ROTATION,
                assembly_reference_early_tail::TRANSLATION,
                assembly_reference_early_tail::UNIT,
            );
            match (early_site, early_transform) {
                (Some(site), Ok(transform)) => (site, Ok(transform), true),
                _ => return Err(reason),
            }
        }
    };
    let grounded = match View::u32_le_at(bytes, assembly_reference::STATE) {
        Some(STATE_GROUNDED) => Some(true),
        Some(state) if STATES_FREE.contains(&state) => Some(false),
        _ => None,
    };
    Ok(Stored {
        site,
        shifted_tail,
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
pub(crate) struct LinkPath {
    pub(crate) path: NonBlankString,
    /// Whether the `0xDEAD` Unicode extension did not read and the ANSI path
    /// was kept as a fallback that may be the short (8.3) form.
    pub(crate) short_assumed: bool,
}

/// Loss note charged when a site's link stream falls back to its ANSI path
/// because its Unicode extension does not read (§9.3).
pub(crate) fn short_path_loss(site: u32) -> LossNote {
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
    let length = usize::try_from(View::u32_le_at(
        bytes,
        at.checked_add(file_moniker::PATH_LEN)?,
    )?)
    .ok()?;
    let start = at.checked_add(file_moniker::LEN)?;
    let end = start.checked_add(length)?;
    let (terminator, text) = bytes.get(start..end)?.split_last()?;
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
    let count = usize::try_from(View::u32_le_at(
        bytes,
        base.checked_add(file_moniker_extension::PATH_BYTES)?,
    )?)
    .ok()?;
    if size != count.checked_add(EXTENSION_FIXED)? || count % 2 != 0 {
        return None;
    }
    let start = base.checked_add(file_moniker_extension::LEN)?;
    let end = start.checked_add(count)?;
    let raw = bytes.get(start..end)?;
    let mut units = Vec::with_capacity(raw.len() / 2);
    for pair in raw.chunks_exact(2) {
        units.push(View::u16_le_at(pair, 0)?);
    }
    while units.last() == Some(&0) {
        units.pop();
    }
    if units.contains(&0) {
        return None;
    }
    let path = NonBlankString::new(String::from_utf16(&units).ok()?)?;
    Some((path, end))
}

/// The document path of a site's link stream: the first moniker's path, or
/// the second's where the first does not read. The second moniker is the next
/// occurrence of the moniker CLSID after the first one's end.
pub(crate) fn link_path(bytes: &[u8]) -> Option<LinkPath> {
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

/// A structure item that states one object: the flags of a leaf entry, or
/// `None` for a node, which states no flags.
type StructureItem = (u32, Option<u32>);

/// The end of the property list at `at`: a `u32` count `p` and `p` pairs of
/// `u32`.
fn property_list_end(bytes: &[u8], at: usize) -> Option<usize> {
    let count = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    let body = count.checked_mul(occurrence_structure_property::LEN)?;
    let end = at.checked_add(4)?.checked_add(body)?;
    (end <= bytes.len()).then_some(end)
}

/// The item at `at` in `bytes` and the offset after it (§9.4), or `None` where
/// it does not parse. A leaf entry is followed by its property list where its
/// detail word has `PROPERTY_LIST_FLAG`. A node has the head
/// `occurrence_structure_node`, the property list on the same condition, a
/// `u32` member count and the members. Every object the items state is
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
    let leaf = first != occurrence_structure_node::MARKER_VALUE;
    let (Some(detail), Some(object), Some(mut next)) = (
        at.checked_add(occurrence_structure_node::DETAIL),
        at.checked_add(occurrence_structure_node::OBJECT),
        at.checked_add(occurrence_structure_node::LEN),
    ) else {
        return Ok(None);
    };
    let (Some(detail), Some(object)) = (
        View::u32_le_at(bytes, detail),
        View::u32_le_at(bytes, object),
    ) else {
        return Ok(None);
    };
    if leaf && detail & EXTRA_WORDS_FLAG != 0 {
        let Some(end) = at.checked_add(occurrence_structure_entry::LEN) else {
            return Ok(None);
        };
        if end > bytes.len() {
            return Ok(None);
        }
        next = end;
    }
    if detail & PROPERTY_LIST_FLAG != 0 {
        let Some(end) = property_list_end(bytes, next) else {
            return Ok(None);
        };
        next = end;
    }
    if leaf {
        objects.push((object, Some(first)));
        return Ok(Some(next));
    }
    objects.push((object, None));
    let _depth = ctx.enter_nested("Solid Edge occurrence structure nesting")?;
    let Some(members) = View::u32_le_at(bytes, next).and_then(|count| usize::try_from(count).ok())
    else {
        return Ok(None);
    };
    let Some(mut next) = next.checked_add(4) else {
        return Ok(None);
    };
    // A member takes at least the 12 bytes of a node head.
    let room = bytes
        .len()
        .checked_sub(next)
        .map(|rest| rest / occurrence_structure_node::LEN);
    if room.is_none_or(|room| members > room) {
        return Ok(None);
    }
    // The members are objects of the referenced document, not of this one: a
    // nested item states none of this document's occurrences.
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
/// occurrence object, `None` for a node, or `None` where the stream does not
/// parse to its end for its stated count or states an object twice.
fn structure_flags(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<BTreeMap<u32, Option<u32>>>, CodecError> {
    let Some(count) = View::u32_le_at(bytes, occurrence_structure_header::COUNT)
        .and_then(|count| usize::try_from(count).ok())
    else {
        return Ok(None);
    };
    let mut at = occurrence_structure_header::LEN;
    let room = bytes
        .len()
        .checked_sub(at)
        .map(|rest| rest / occurrence_structure_node::LEN);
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
        // The first object is the item's own; the rest are nested members.
        let Some(&(object, entry)) = item.first() else {
            return Ok(None);
        };
        if flags.insert(object, entry).is_some() {
            return Ok(None);
        }
    }
    Ok((at == bytes.len()).then_some(flags))
}

/// The object identifiers of the hidden occurrences, or `None` where the
/// visibility stream is absent or does not read.
fn hidden_occurrences<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &DocStreams<'_, 'a>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<BTreeSet<u32>>, CodecError> {
    let Some(view) = snapshot
        .stream(VISIBILITY_STREAM)
        .and_then(|entry| snapshot.open(ctx, entry).ok())
    else {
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

pub(crate) fn site_stream(site: u32) -> String {
    format!("JSite{site}/\u{1}Ole")
}

/// Charge the occurrences of an assembly whose cluster does not open.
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

/// State the occurrences of an assembly on the root definition.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    snapshot: &DocStreams<'_, '_>,
    psm: Result<(&Cluster<'_>, &TypeTable), &ClusterMapError>,
    root: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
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
            return Ok(());
        }
        Err(ClusterMapError::Invalid(reason)) => {
            unread(losses, reason);
            return Ok(());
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
    }
    let Some(listing) = listing else {
        snapshot.charge_mismatch(&[], losses);
        return Ok(());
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
            cluster.object(entry.object).is_some_and(|object| {
                types
                    .class_name(object.form, object.flags)
                    .is_some_and(|name| REFERENCE_CLASSES.contains(&name))
            })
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
    let mut definitions: BTreeMap<u32, ProductDefinitionId> = BTreeMap::new();
    let mut placed = BTreeSet::new();
    let mut new_definitions = Vec::new();
    let mut occurrences = Vec::new();
    let stale = pattern::stale_references(cluster, types);
    let mut attachments: Option<attachments::Attachments> = None;
    let mut attachments_loaded = false;
    let mut placements = relations::Placements::new();
    let mut occurrence_designs = BTreeMap::new();
    for id in ids.into_iter().filter(|id| snapshot.lists(*id)) {
        if stale.contains(&id) {
            losses.push(SolidEdgeLossCode::AssemblyPatternCopyExcluded.note(format!(
                "reference object {id:#x} is a stale pattern copy; it is not an occurrence and \
                 is not transferred"
            )));
            continue;
        }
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
                continue;
            }
        };
        if stored.shifted_tail {
            losses.push(SolidEdgeLossCode::AssemblyReferenceTailShifted.note(format!(
                "occurrence object {id:#x} uses the tail 12 bytes earlier; its site and placement select this layout"
            )));
        }
        if stored.grounded.is_none() {
            losses.push(SolidEdgeLossCode::AssemblyGroundingUnread.note(format!(
                "occurrence object {id:#x} has an unknown grounding state; grounding is not transferred"
            )));
        }
        occurrence_designs.insert(
            occurrence_id(id),
            OccurrenceDesign {
                grounded: stored.grounded,
                configuration: None,
                arrangements: Vec::new(),
                flexible: None,
                parameters: BTreeMap::new(),
            },
        );
        ctx.charge_entities(1, "project Solid Edge occurrence")?;
        let prototype = match definitions.get(&stored.site) {
            Some(prototype) => prototype.clone(),
            None => {
                ctx.charge_entities(1, "project Solid Edge referenced document")?;
                let mut link = snapshot
                    .stream(&site_stream(stored.site))
                    .and_then(|entry| snapshot.open(ctx, entry).ok())
                    .and_then(|view| link_path(view.window()))
                    .map(|found| {
                        if found.short_assumed {
                            losses.push(short_path_loss(stored.site));
                        }
                        found.path
                    });
                if link.is_none() {
                    if !attachments_loaded {
                        attachments_loaded = true;
                        attachments = match snapshot.stream(attachments::STREAM) {
                            Some(entry) => match snapshot.open(ctx, entry) {
                                Ok(view) => attachments::read(view.window()),
                                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                                Err(_) => None,
                            },
                            None => None,
                        };
                    }
                    link = attachments
                        .as_ref()
                        .and_then(|table| table.path(stored.site))
                        .cloned();
                }
                if link.is_none() {
                    losses.push(SolidEdgeLossCode::AssemblyReferenceUnread.note(format!(
                        "the link of site object {:#x} does not read; its occurrences are kept \
                         without a document path",
                        stored.site
                    )));
                }
                let prototype = site_definition(stored.site);
                new_definitions.push(ProductDefinition::new(
                    prototype.clone(),
                    Storage::External(ExternalDocument {
                        path: link,
                        ..ExternalDocument::default()
                    }),
                ));
                definitions.insert(stored.site, prototype.clone());
                prototype
            }
        };
        let transform = match stored.transform {
            Ok(transform) => Some(transform),
            Err(reason) => {
                losses.push(SolidEdgeLossCode::AssemblyOccurrenceUnread.note(format!(
                    "the placement of occurrence object {id:#x} does not read: {reason}; the \
                     occurrence states no placement"
                )));
                None
            }
        };
        placements.insert(
            id,
            relations::Placed {
                occurrence: occurrence_id(id),
                transform,
                grounded: stored.grounded,
            },
        );
        let mut occurrence = Occurrence::new(occurrence_id(id), prototype, transform);
        occurrence.name = names
            .get(&id)
            .and_then(|text| occurrence_name(id, text, losses));
        occurrences.push((id, occurrence));
    }
    if occurrences.is_empty() {
        return Ok(());
    }
    let structure = match snapshot
        .stream(STRUCTURE_STREAM)
        .and_then(|entry| snapshot.open(ctx, entry).ok())
    {
        Some(view) => structure_flags(ctx, view.window())?,
        None => None,
    };
    let hidden = if snapshot.stream(STRUCTURE_STREAM).is_none() {
        hidden_occurrences(ctx, snapshot, losses)?
    } else {
        None
    };
    match (&structure, hidden) {
        (Some(flags), _) => {
            for (id, occurrence) in &mut occurrences {
                let entry = flags.get(id);
                occurrence.suppressed = Some(entry.is_none());
                occurrence.visible = entry.copied().flatten().map(|bits| bits & HIDDEN_FLAG == 0);
            }
        }
        (None, Some(hidden)) => {
            for (id, occurrence) in &mut occurrences {
                occurrence.visible = Some(!hidden.contains(id));
            }
        }
        (None, None) => losses.push(SolidEdgeLossCode::AssemblyVisibilityUnread.note(
            "the occurrence structure list does not read; the occurrences state no suppression \
             or visibility",
        )),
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
    if let Some(scope) = ir
        .design
        .scopes
        .iter_mut()
        .find(|scope| scope.definition == *root)
    {
        scope.occurrences.extend(occurrence_designs);
    } else if !occurrence_designs.is_empty() {
        ir.design.scopes.push(DesignScope {
            definition: root.clone(),
            occurrences: occurrence_designs,
            roots: Vec::new(),
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });
    }
    ir.model.product_definitions.extend(new_definitions);
    ir.model.occurrences.extend(occurrences);
    pattern::project(cluster, types, &stated, root, ir, losses);
    relations::project(ctx, token, (cluster, types), &placements, root, ir, losses)
}

#[cfg(test)]
mod tests;
