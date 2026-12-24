// SPDX-License-Identifier: Apache-2.0
//! PSM object storage: the space map, the cluster objects and the type table
//! (`docs/formats/solidedge.md` §3).
//!
//! Every reader returns `None` for a stream that does not parse to the
//! grammar the specification states; the caller turns that into a loss. A
//! count read from the stream is checked against the bytes that remain before
//! any loop runs, and no collection is sized from a parsed count.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compound::CompoundStreamEntry;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::layout::{
    cluster_header, cluster_table_entry, cluster_table_header, object_frame, space_map_header,
    space_map_item, type_compact_record, type_declaration,
    type_table_section_header as section_header,
};

/// The stream that maps cluster streams to their space-map identifiers (§3.1).
const CLUSTER_TABLE_STREAM: &str = "PSMclustertable";
/// The stream name of cluster 0.
const CLUSTER_ZERO_NAME: &str = "PSMcluster0";
/// The type table.
pub(crate) const TYPE_TABLE_STREAM: &str = "PSMtypetable";

/// Bit of a space-map item's flags that selects the class rule's declaration
/// branch (§3.1, §3.3).
const DECLARATION_FLAG: u16 = 0x2000;
/// The compact-record value that names no declaration (§3.3).
const NO_DECLARATION: u16 = 0xFFFF;
/// Bits below the form in an item's form word (§3.1).
const FORM_SHIFT: u32 = 6;

/// Low bits of an object identifier that hold its serial (§3.1).
const SERIAL_BITS: u32 = 13;

/// One item of a space map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpaceItem {
    /// The object's offset in the cluster stream.
    pub(crate) offset: usize,
    /// The object identifier.
    pub(crate) id: u32,
    /// The item's form word; the object's form is this value shifted right by
    /// six bits.
    pub(crate) form_word: u16,
    /// The item's flags.
    pub(crate) flags: u16,
}

/// A parsed space map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpaceMap {
    items: Vec<SpaceItem>,
    /// The serials of the free list.
    free: BTreeSet<u16>,
}

impl SpaceMap {
    /// Parse a space-map stream. The items end at the stream end.
    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.get(..space_map_header::MAGIC_VALUE.len())? != space_map_header::MAGIC_VALUE {
            return None;
        }
        let count = usize::from(View::u16_le_at(bytes, space_map_header::ITEM_COUNT)?);
        let free = usize::from(View::u16_le_at(bytes, space_map_header::FREE_COUNT)?);
        let first_free = space_map_header::LEN;
        let mut at = first_free.checked_add(free.checked_mul(2)?)?;
        if count > bytes.len().checked_sub(at)? / space_map_item::LEN {
            return None;
        }
        let free = (first_free..at)
            .step_by(2)
            .map(|offset| View::u16_le_at(bytes, offset))
            .collect::<Option<BTreeSet<_>>>()?;
        let mut items = Vec::new();
        for _ in 0..count {
            let length = usize::from(View::u16_le_at(
                bytes,
                at.checked_add(space_map_item::LENGTH)?,
            )?);
            // The length word does not count itself.
            let size = length.checked_add(2)?;
            if size < space_map_item::LEN {
                return None;
            }
            let end = at.checked_add(size)?;
            if end > bytes.len() {
                return None;
            }
            items.push(SpaceItem {
                offset: usize::try_from(View::u32_le_at(
                    bytes,
                    at.checked_add(space_map_item::OBJECT_OFFSET)?,
                )?)
                .ok()?,
                id: View::u32_le_at(bytes, at.checked_add(space_map_item::OBJECT_ID)?)?,
                form_word: View::u16_le_at(bytes, at.checked_add(space_map_item::FORM_WORD)?)?,
                flags: View::u16_le_at(bytes, at.checked_add(space_map_item::FLAGS)?)?,
            });
            at = end;
        }
        (at == bytes.len()).then_some(Self { items, free })
    }

    /// The items in stored order.
    #[cfg(test)]
    pub(crate) fn items(&self) -> &[SpaceItem] {
        &self.items
    }
}

/// One object of a cluster: its frame fields and its bytes, frame included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Object<'a> {
    pub(crate) id: u32,
    pub(crate) form: u16,
    pub(crate) flags: u16,
    pub(crate) bytes: &'a [u8],
}

/// Why the space maps assigned to `PSMcluster0` could not be loaded.
pub(crate) enum ClusterMapError {
    /// A stream could not be opened without hitting a session resource limit.
    Read(String),
    /// A required stream is absent, malformed, or names an overflowing cluster.
    Invalid(String),
}

impl ClusterMapError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Read(message) | Self::Invalid(message) => message,
        }
    }
}

/// Space maps assigned to `PSMcluster0`, and the reason if cluster 0 fell back
/// to `PSMspacemap/0x00000000` without a readable `PSMclustertable` (§3.1).
pub(crate) struct ClusterMaps {
    pub(crate) maps: Vec<(u32, SpaceMap)>,
    pub(crate) cluster_table_assumed: Option<String>,
}

/// Parsed space maps and type table for a document's cluster 0.
pub(crate) struct DocumentMaps {
    pub(crate) maps: Vec<(u32, SpaceMap)>,
    pub(crate) types: TypeTable,
    pub(crate) cluster_table_assumed: Option<String>,
}

/// Open and parse `PSMtypetable` and every space map assigned to `PSMcluster0`
/// by `PSMclustertable` (§3.1).
pub(crate) fn open_document_maps<'a, 's>(
    lookup: impl Fn(&str) -> Option<&'s CompoundStreamEntry>,
    open: impl Fn(&'s CompoundStreamEntry) -> Result<View<'a>, CodecError>,
) -> Result<Result<DocumentMaps, ClusterMapError>, CodecError> {
    let cluster_maps = match open_cluster_maps(&lookup, &open)? {
        Ok(maps) => maps,
        Err(error) => return Ok(Err(error)),
    };
    let Some(types_entry) = lookup(TYPE_TABLE_STREAM) else {
        return Ok(Err(ClusterMapError::Invalid(
            "the PSM space map or type table is absent".to_owned(),
        )));
    };
    let types = match open(types_entry) {
        Ok(types) => types,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            return Ok(Err(ClusterMapError::Read(format!(
                "the PSM space map or type table could not be read: {error}"
            ))));
        }
    };
    let Some(types) = TypeTable::parse(types.window()) else {
        return Ok(Err(ClusterMapError::Invalid(
            "the PSM space map or type table does not parse".to_owned(),
        )));
    };
    Ok(Ok(DocumentMaps {
        maps: cluster_maps.maps,
        types,
        cluster_table_assumed: cluster_maps.cluster_table_assumed,
    }))
}

/// Open and parse every space map assigned to `PSMcluster0` by
/// `PSMclustertable` (§3.1). When `PSMclustertable` is absent, cannot be
/// opened without hitting a resource limit, or does not parse, assume cluster
/// `0` uses `PSMspacemap/0x00000000`.
pub(crate) fn open_cluster_maps<'a, 's>(
    lookup: impl Fn(&str) -> Option<&'s CompoundStreamEntry>,
    open: impl Fn(&'s CompoundStreamEntry) -> Result<View<'a>, CodecError>,
) -> Result<Result<ClusterMaps, ClusterMapError>, CodecError> {
    let (ids, cluster_table_assumed) = match lookup(CLUSTER_TABLE_STREAM) {
        None => (
            vec![0],
            Some(
                "the PSM cluster table is absent; cluster 0 is assumed to use \
                 PSMspacemap/0x00000000"
                    .to_owned(),
            ),
        ),
        Some(table) => match open(table) {
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => (
                vec![0],
                Some(format!(
                    "the PSM cluster table could not be read ({error}); cluster 0 is assumed to \
                     use PSMspacemap/0x00000000"
                )),
            ),
            Ok(table) => match cluster_zero_ids(table.window()) {
                Some(ids) => (ids, None),
                None => (
                    vec![0],
                    Some(
                        "the PSM cluster table does not parse; cluster 0 is assumed to use \
                         PSMspacemap/0x00000000"
                            .to_owned(),
                    ),
                ),
            },
        },
    };
    let mut maps = Vec::new();
    for id in ids {
        let Some(path) = space_map_stream(id) else {
            return Ok(Err(ClusterMapError::Invalid(
                "a PSM cluster identifier overflows its space-map path".to_owned(),
            )));
        };
        let Some(entry) = lookup(&path) else {
            return Ok(Err(ClusterMapError::Invalid(format!(
                "PSM space map {path} is absent"
            ))));
        };
        let stream = match open(entry) {
            Ok(stream) => stream,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                return Ok(Err(ClusterMapError::Read(format!(
                    "PSM space map {path} could not be read: {error}"
                ))));
            }
        };
        let Some(map) = SpaceMap::parse(stream.window()) else {
            return Ok(Err(ClusterMapError::Invalid(format!(
                "PSM space map {path} does not parse"
            ))));
        };
        maps.push((id, map));
    }
    Ok(Ok(ClusterMaps {
        maps,
        cluster_table_assumed,
    }))
}

/// The space-map stream path of cluster `cluster_id` (§3.1).
fn space_map_stream(cluster_id: u32) -> Option<String> {
    (cluster_id >> (u32::BITS - SERIAL_BITS) == 0)
        .then(|| format!("PSMspacemap/{:#010x}", cluster_id << SERIAL_BITS))
}

/// Parse `PSMclustertable` and return the cluster identifiers assigned to
/// `PSMcluster0`, in stored order (§3.1).
fn cluster_zero_ids(bytes: &[u8]) -> Option<Vec<u32>> {
    if bytes.get(..cluster_table_header::MAGIC_VALUE.len())? != cluster_table_header::MAGIC_VALUE {
        return None;
    }
    let count = usize::try_from(View::u32_le_at(bytes, cluster_table_header::ENTRY_COUNT)?).ok()?;
    if View::u32_le_at(bytes, cluster_table_header::MARKER)? != cluster_table_header::MARKER_VALUE {
        return None;
    }
    let mut at = cluster_table_header::LEN;
    if count > bytes.len().checked_sub(at)? / cluster_table_entry::LEN {
        return None;
    }
    let mut found = None;
    for expected in 0..count {
        let name_len = usize::try_from(View::u32_le_at(
            bytes,
            at.checked_add(cluster_table_entry::NAME_LEN)?,
        )?)
        .ok()?;
        if name_len < 2 || name_len % 2 != 0 {
            return None;
        }
        if *bytes.get(at.checked_add(cluster_table_entry::FLAG)?)?
            != cluster_table_entry::FLAG_VALUE
        {
            return None;
        }
        let index = usize::from(View::u16_le_at(
            bytes,
            at.checked_add(cluster_table_entry::INDEX)?,
        )?);
        if index != expected {
            return None;
        }
        let cid_count = usize::try_from(View::u32_le_at(
            bytes,
            at.checked_add(cluster_table_entry::CLUSTER_COUNT)?,
        )?)
        .ok()?;
        let cids_at = at.checked_add(cluster_table_entry::LEN)?;
        let cid_bytes = cid_count.checked_mul(4)?;
        let name_at = cids_at.checked_add(cid_bytes)?;
        let name_end = name_at.checked_add(name_len)?;
        let name_raw = bytes.get(name_at..name_end)?;
        if name_raw.get(name_len - 2..) != Some(&[0, 0]) {
            return None;
        }
        let units = (0..name_len / 2 - 1)
            .map(|unit| View::u16_le_at(name_raw, unit * 2))
            .collect::<Option<Vec<u16>>>()?;
        if units.contains(&0) {
            return None;
        }
        let name = String::from_utf16(&units).ok()?;
        let mut cids = Vec::new();
        let mut seen = BTreeSet::new();
        for idx in 0..cid_count {
            let cid = View::u32_le_at(bytes, cids_at.checked_add(idx.checked_mul(4)?)?)?;
            if !seen.insert(cid) {
                return None;
            }
            cids.push(cid);
        }
        if name == CLUSTER_ZERO_NAME {
            if found.is_some() || cids.is_empty() {
                return None;
            }
            found = Some(cids);
        }
        at = name_end;
    }
    (at == bytes.len()).then_some(found?)
}

/// A cluster stream read through one or more space maps.
#[derive(Debug, Clone)]
pub(crate) struct Cluster<'a> {
    bytes: &'a [u8],
    items: Vec<SpaceItem>,
    by_id: BTreeMap<u32, usize>,
    free_lists: BTreeMap<u32, &'a BTreeSet<u16>>,
}

impl<'a> Cluster<'a> {
    /// Check the cluster header against the space maps assigned to this stream
    /// by `PSMclustertable` (§3.1). An object whose frame does not match its
    /// item is unreadable on its own; the cluster stays readable.
    pub(crate) fn parse_many(bytes: &'a [u8], maps: &'a [(u32, SpaceMap)]) -> Option<Self> {
        if View::u32_le_at(bytes, cluster_header::MAGIC)? != cluster_header::MAGIC_VALUE {
            return None;
        }
        let count = usize::try_from(View::u32_le_at(bytes, cluster_header::OBJECT_COUNT)?).ok()?;
        let mut items = Vec::new();
        let mut free_lists = BTreeMap::new();
        for (cluster_id, map) in maps {
            if free_lists.insert(*cluster_id, &map.free).is_some() {
                return None;
            }
            for item in &map.items {
                if item.id >> SERIAL_BITS != *cluster_id {
                    return None;
                }
                items.push(*item);
            }
        }
        if count != items.len() {
            return None;
        }
        items.sort_by_key(|item| item.offset);
        if items
            .windows(2)
            .any(|pair| pair[0].offset >= pair[1].offset)
        {
            return None;
        }
        let mut by_id = BTreeMap::new();
        for (index, item) in items.iter().enumerate() {
            if by_id.insert(item.id, index).is_some() {
                return None;
            }
        }
        Some(Self {
            bytes,
            items,
            by_id,
            free_lists,
        })
    }

    /// The object at item `index`, when its bytes lie in the stream and its
    /// frame matches its item.
    fn object_at(&self, index: usize) -> Option<Object<'a>> {
        let item = self.items.get(index)?;
        let end = match self.items.get(index.checked_add(1)?) {
            Some(next) => next.offset,
            None => self.bytes.len(),
        };
        if item.offset < cluster_header::LEN || end > self.bytes.len() {
            return None;
        }
        let bytes = self.bytes.get(item.offset..end)?;
        if bytes.len() < object_frame::LEN {
            return None;
        }
        let form = item.form_word >> FORM_SHIFT;
        let framed = View::u16_le_at(bytes, object_frame::TAG)? == object_frame::TAG_VALUE
            && View::u16_le_at(bytes, object_frame::FORM)? == form
            && View::u32_le_at(bytes, object_frame::OBJECT_ID)? == item.id;
        framed.then_some(Object {
            id: item.id,
            form,
            flags: item.flags,
            bytes,
        })
    }

    /// Whether `id` belongs to a cluster of this stream, names none of its
    /// items, and has its serial in that cluster's free list: the document
    /// deleted that object.
    pub(crate) fn is_freed(&self, id: u32) -> bool {
        let serial = id & ((1 << SERIAL_BITS) - 1);
        let cluster = id >> SERIAL_BITS;
        !self.by_id.contains_key(&id)
            && self.free_lists.get(&cluster).is_some_and(|free| {
                u16::try_from(serial).is_ok_and(|serial| free.contains(&serial))
            })
    }

    /// The object with identifier `id`.
    pub(crate) fn object(&self, id: u32) -> Option<Object<'a>> {
        self.object_at(*self.by_id.get(&id)?)
    }

    /// Every readable object in stored order.
    pub(crate) fn objects(&self) -> impl Iterator<Item = Object<'a>> + '_ {
        (0..self.items.len()).filter_map(|index| self.object_at(index))
    }
}

/// A parsed type table: the class names and the form-to-declaration links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeTable {
    names: Vec<String>,
    links: Vec<u16>,
    finite_relations: usize,
}

impl TypeTable {
    /// Parse a `PSMtypetable` stream: the named declarations, then the
    /// compact records to the stream end.
    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        let declared = section_count(bytes, 0)?;
        let mut at = section_header::LEN;
        if declared > bytes.len().checked_sub(at)? / type_declaration::LEN {
            return None;
        }
        let mut names = Vec::new();
        let mut finite_relations = 0_usize;
        for expected in 0..declared {
            let (name, end) = declaration(bytes, at, expected)?;
            if View::u16_le_at(bytes, at.checked_add(type_declaration::RELATION_WORD)?)?
                != NO_DECLARATION
            {
                finite_relations = finite_relations.checked_add(1)?;
            }
            names.push(name);
            at = end;
        }
        let compact = section_count(bytes, at)?;
        let first = at.checked_add(section_header::LEN)?;
        let end = first.checked_add(compact.checked_mul(type_compact_record::LEN)?)?;
        if end != bytes.len() {
            return None;
        }
        let mut links = Vec::new();
        for index in 0..compact {
            let record = first.checked_add(index.checked_mul(type_compact_record::LEN)?)?;
            links.push(View::u16_le_at(
                bytes,
                record.checked_add(type_compact_record::LINK)?,
            )?);
        }
        Some(Self {
            names,
            links,
            finite_relations,
        })
    }

    /// The number of declarations whose relation word is finite (§3.2).
    pub(crate) fn finite_relations(&self) -> usize {
        self.finite_relations
    }

    pub(crate) fn has_legacy_feature_storage(&self) -> bool {
        self.names.iter().any(|name| name == "PartObject")
    }

    pub(crate) fn has_class(&self, name: &str) -> bool {
        (0..self.links.len().max(self.names.len()))
            .map_while(|i| u16::try_from(i).ok())
            .any(|form| self.class_name(form, 0) == Some(name))
    }

    /// The class name of an object of form `form` whose space-map item has
    /// flags `flags` (§3.3).
    pub(crate) fn class_name(&self, form: u16, flags: u16) -> Option<&str> {
        let name = self.declared_name(form, flags)?;
        Some(assumed_layout(name).unwrap_or(match name {
            "PartObject" => "CLSID_JMPart",
            "GrouFeatureObject" => "CLSID_JMGroup",
            "JMPartOwner" => "CLSID_JMPartOwner",
            "JMPartReference Object" => "CLSID_JMPartReference",
            other => other,
        }))
    }

    /// The class whose layout the decoder assumes for an object of form `form`
    /// with flags `flags`, when the document declares it under an older name
    /// (§4.2).
    pub(crate) fn assumed_class(&self, form: u16, flags: u16) -> Option<&'static str> {
        assumed_layout(self.declared_name(form, flags)?)
    }

    fn declared_name(&self, form: u16, flags: u16) -> Option<&str> {
        let index = usize::from(form);
        let declaration = match self.links.get(index) {
            Some(&link) if flags & DECLARATION_FLAG == 0 && link != NO_DECLARATION => {
                usize::from(link)
            }
            _ => index,
        };
        self.names.get(declaration).map(String::as_str)
    }
}

/// The class whose layout an older operand class name takes by assumption (§4.2).
fn assumed_layout(name: &str) -> Option<&'static str> {
    Some(match name {
        "ProfileSet Object" => "CLSID_JProfileSet",
        "Profile Object" => "CLSID_JProfile",
        "Pattern Profile Object" => "CLSID_JPatternProfile",
        "Profile2d Object" => "CLSID_JProfile2d",
        "Line Object" => "CLSID_JLine2d",
        "Circle Object" => "CLSID_JCircle2d",
        "Arc Object" => "CLSID_JArc2d",
        "Hole2d Object" => "CLSID_JHole2d",
        "KeyPoint Constraint" => "CLSID_JKeyPoint2d",
        "OnElement Constraint" => "CLSID_JPointOn2d",
        "Horizontal Constraint" => "CLSID_JHoriz2d",
        "Vertical Constraint" => "CLSID_JVert2d",
        "Concentric Constraint" => "CLSID_JConcentric2d",
        "Equal Constraint" => "CLSID_JEqual2d",
        "Parallel Constraint" => "CLSID_JParallel2d",
        "Tangent Constraint" => "CLSID_JTangent2d",
        "ReferenceAxisObject" => "CLSID_JMRefAxis",
        "Rectangular Pattern Object" => "CLSID_JPattern2d",
        "JDim Object" => "CLSID_JDim",
        "Hole Data Holder" => "CLSID_JMHolePropData",
        "TopologyProxyObject" => "CLSID_JMTopologyProxy",
        "Construction object" => "CLSID_JMConstruction",
        _ => return None,
    })
}

/// The record count of the section header at `at`, when its two counts are
/// equal.
fn section_count(bytes: &[u8], at: usize) -> Option<usize> {
    let magic = bytes.get(at..at.checked_add(section_header::MAGIC_VALUE.len())?)?;
    if magic != section_header::MAGIC_VALUE {
        return None;
    }
    let count = View::u16_le_at(bytes, at.checked_add(section_header::COUNT)?)?;
    let repeat = View::u16_le_at(bytes, at.checked_add(section_header::COUNT_REPEAT)?)?;
    (count == repeat).then_some(usize::from(count))
}

/// The class name of the named declaration at `at` and the offset after it.
fn declaration(bytes: &[u8], at: usize, expected: usize) -> Option<(String, usize)> {
    let index = usize::try_from(View::u32_le_at(
        bytes,
        at.checked_add(type_declaration::INDEX)?,
    )?)
    .ok()?;
    let fixed = View::u16_le_at(bytes, at.checked_add(type_declaration::MARKER_ONE)?)?
        == type_declaration::MARKER_ONE_VALUE;
    if index != expected || !fixed {
        return None;
    }
    let name_len = usize::from(View::u16_le_at(
        bytes,
        at.checked_add(type_declaration::NAME_LEN)?,
    )?);
    let name_at = at.checked_add(type_declaration::LEN)?;
    let name_end = name_at.checked_add(name_len)?;
    let (terminator, name) = bytes.get(name_at..name_end)?.split_last()?;
    if *terminator != 0 || !name.is_ascii() {
        return None;
    }
    let text_len = usize::from(View::u16_le_at(bytes, name_end)?);
    let end = name_end.checked_add(2)?.checked_add(text_len)?;
    if end > bytes.len() {
        return None;
    }
    Some((String::from_utf8(name.to_vec()).ok()?, end))
}

#[cfg(test)]
mod tests;
