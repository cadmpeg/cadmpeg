// SPDX-License-Identifier: Apache-2.0
//! Entries of the feature reference lists in `MdlRefInfo`.

use crate::psb;
use cadmpeg_core::decode::View;

const LABELLED_LIST: &[u8] = b"\xe0\x00ref_info_arr\0";
const RESERVED_ID: u8 = 0xf5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry<'a> {
    pub(crate) entity: u32,
    pub(crate) kind: u32,
    /// The source feature, or zero in an entry that names none.
    pub(crate) feature: u32,
    pub(crate) name: &'a [u8],
    pub(crate) attribute: u32,
    /// The search keys, which are the curves in a reference to sketch curves.
    /// A reserved key names nothing and is left out.
    pub(crate) keys: Vec<u32>,
}

/// An entry with the offsets of its first byte and of the byte after its
/// attribute.
struct Placed<'a> {
    entry: Entry<'a>,
    /// Whether the identifier of the entry is reserved.
    reserved: bool,
    start: usize,
    end: usize,
}

struct Head {
    count: usize,
    class: u32,
    /// The offset of the `f7 <class>` that precedes the first entry.
    entry_class: Option<usize>,
    entries: usize,
}

fn view_at(payload: &[u8], start: usize) -> Option<View<'_>> {
    let mut view = View::over_retained(payload);
    view.seek(start)?;
    Some(view)
}

fn identity(view: &mut View<'_>) -> Option<u32> {
    let packed = matches!(view.unread().first(), Some(0xc0..=0xdf));
    let (id, end) = psb::packed_compact_int(view.window(), view.position())?;
    (!packed || id >= 0x4000).then_some(())?;
    view.seek(end)?;
    Some(id)
}

/// A name that ends at its first zero byte.
fn text<'a>(view: &mut View<'a>) -> Option<&'a [u8]> {
    let length = view.unread().iter().take(256).position(|byte| *byte == 0)?;
    let name = view.take(length)?;
    (!name.iter().any(u8::is_ascii_control)).then_some(())?;
    psb::expect(view, &[0])?;
    Some(name)
}

/// The owner of the list at `start`, and the head of that list.
fn head(payload: &[u8], start: usize) -> Option<(u32, Head)> {
    let mut view = view_at(payload, start)?;
    let owner = identity(&mut view)?;
    psb::expect(&mut view, &[0xf6])?;
    psb::skip_class_ref(&mut view, psb::complete_compact)?;
    let array = psb::array_header(&mut view, psb::complete_compact).ok()?;
    psb::expect(&mut view, &[psb::token::COMPOUND_CLOSE])?;
    let entry_class = view.position();
    psb::expect(&mut view, &[psb::token::ENTITY_REF])?;
    (psb::complete_compact(&mut view)? == array.class.checked_add(1)?).then_some(())?;
    Some((
        owner,
        Head {
            count: array.count.get(),
            class: array.class,
            entry_class: Some(entry_class),
            entries: view.position(),
        },
    ))
}

fn labelled_head(payload: &[u8], start: usize) -> Option<Head> {
    let mut view = view_at(payload, start)?;
    psb::expect(&mut view, LABELLED_LIST)?;
    let array = psb::array_header(&mut view, psb::complete_compact).ok()?;
    psb::expect(&mut view, &[psb::token::COMPOUND_CLOSE])?;
    Some(Head {
        count: array.count.get(),
        class: array.class,
        entry_class: None,
        entries: view.position(),
    })
}

fn entry(payload: &[u8], start: usize) -> Option<Placed<'_>> {
    let mut view = view_at(payload, start)?;
    let reserved = psb::consume_if(&mut view, RESERVED_ID)?;
    let entity = identity(&mut view)?;
    let kind = psb::complete_compact(&mut view)?;
    let feature = identity(&mut view)?;
    let name = text(&mut view)?;
    let named = feature != 0;
    (named != name.is_empty() && !(named && reserved)).then_some(())?;
    for _ in 0..2 {
        (psb::consume_if(&mut view, RESERVED_ID)? == reserved).then_some(())?;
        (identity(&mut view)? == entity).then_some(())?;
    }
    let attribute = psb::complete_compact(&mut view)?;
    Some(Placed {
        entry: Entry {
            entity,
            kind,
            feature,
            name,
            attribute,
            keys: Vec::new(),
        },
        reserved,
        start,
        end: view.position(),
    })
}

/// The first entry of a labelled list. It stores every field under its label.
fn labelled_entry(payload: &[u8], start: usize) -> Option<Placed<'_>> {
    fn field(
        view: &mut View<'_>,
        label: &[u8],
        read: fn(&mut View<'_>) -> Option<u32>,
    ) -> Option<u32> {
        psb::expect(view, label)?;
        read(view)
    }
    let mut view = view_at(payload, start)?;
    let entity = field(&mut view, b"\xe0\x01id\0", identity)?;
    let kind = field(&mut view, b"\xe0\x01type\0", psb::complete_compact)?;
    let feature = field(&mut view, b"\xe0\x01feat_id\0", identity)?;
    psb::expect(&mut view, b"\xe0\x0afeat_name\0")?;
    let name = text(&mut view)?;
    (feature != 0 && !name.is_empty()).then_some(())?;
    (field(&mut view, b"\xe0\x01own_ref_id\0", identity)? == entity).then_some(())?;
    (field(&mut view, b"\xe0\x01new_id\0", identity)? == entity).then_some(())?;
    let attribute = field(&mut view, b"\xe0\x01attributes\0", psb::complete_compact)?;
    let end = view.position();
    Some(Placed {
        entry: Entry {
            entity,
            kind,
            feature,
            name,
            attribute,
            keys: Vec::new(),
        },
        reserved: false,
        start,
        end: psb::expect(&mut view, b"\xe0\x01srch_keys\0").map_or(end, |()| view.position()),
    })
}

/// The search keys at `view` that name something. Only an entry with a reserved
/// identifier can have reserved keys.
fn search_keys(view: &mut View<'_>, reserved: bool) -> Option<Vec<u32>> {
    let read_key = |view: &mut View<'_>| {
        let marked = reserved && psb::consume_if(view, RESERVED_ID)?;
        identity(view).map(|key| (!marked).then_some(key))
    };
    let mut keys = Vec::new();
    if psb::consume_if(view, psb::token::ARRAY_OPEN)? {
        let count = psb::complete_compact(view)?;
        let count = view.counted(u64::from(count), 1)?;
        for _ in 0..count.get() {
            keys.extend(read_key(view)?);
        }
    } else {
        while let Some(key) = read_key(view) {
            keys.extend(key);
        }
    }
    Some(keys)
}

/// The start of the entry after the search keys that end at `view`: past the
/// optional class of the list and the close.
fn next_entry(mut view: View<'_>, class: u32) -> Option<usize> {
    if psb::consume_if(&mut view, 0xf1)? {
        psb::expect(&mut view, &[psb::token::ENTITY_REF])?;
        (psb::complete_compact(&mut view)? == class).then_some(())?;
    }
    psb::expect(&mut view, &[psb::token::COMPOUND_CLOSE])?;
    Some(view.position())
}

/// The entries of a list up to its stored count, or up to the first one that
/// does not close.
fn read<'a>(payload: &'a [u8], head: &Head) -> Vec<Placed<'a>> {
    let mut placed = Vec::new();
    let mut next = Some(head.entries);
    while placed.len() < head.count {
        let Some(start) = next else {
            break;
        };
        let found = if placed.is_empty() && head.entry_class.is_none() {
            labelled_entry(payload, start)
        } else {
            entry(payload, start)
        };
        let Some(mut found) = found else {
            break;
        };
        next = view_at(payload, found.end).and_then(|mut view| {
            found.entry.keys = search_keys(&mut view, found.reserved)?;
            next_entry(view, head.class)
        });
        placed.push(found);
    }
    placed
}

fn list_can_start(payload: &[u8], start: usize) -> bool {
    start == 0
        || start.checked_sub(1).and_then(|before| payload.get(before))
            == Some(&psb::token::COMPOUND_CLOSE)
}

fn heads(payload: &[u8]) -> impl Iterator<Item = (u32, Head)> + '_ {
    (0..payload.len())
        .filter(move |start| list_can_start(payload, *start))
        .filter_map(move |start| head(payload, start))
}

pub(crate) fn owners(payload: &[u8]) -> impl Iterator<Item = u32> + '_ {
    heads(payload).map(|(owner, _)| owner)
}

/// The entries of the lists of `owner`, or none when a list does not hold its
/// stored count.
pub(crate) fn entries(payload: &[u8], owner: u32) -> Vec<Entry<'_>> {
    let mut result = Vec::new();
    for (_, head) in heads(payload).filter(|(id, _)| *id == owner) {
        let placed = read(payload, &head);
        if placed.len() != head.count {
            return Vec::new();
        }
        result.extend(placed.into_iter().map(|placed| placed.entry));
    }
    result
}

/// The head of the positional or labelled list at `start`.
fn list_head(payload: &[u8], start: usize) -> Option<Head> {
    if list_can_start(payload, start) {
        if let Some((_, head)) = head(payload, start) {
            return Some(head);
        }
    }
    labelled_head(payload, start)
}

/// The number of lists that hold an entry and break off before their stored
/// count.
pub(crate) fn incomplete(payload: &[u8]) -> usize {
    (0..payload.len())
        .filter_map(|start| list_head(payload, start))
        .filter(|head| {
            let read = read(payload, head).len();
            read != 0 && read < head.count
        })
        .count()
}

/// The entries of the list at `start` that name a feature, and the offset after
/// the last entry that closed.
pub(super) fn names_at(
    payload: &[u8],
    start: usize,
) -> Option<(Vec<super::FeatureReferenceName>, usize)> {
    let head = list_head(payload, start)?;
    let placed = read(payload, &head);
    let end = placed.last()?.end;
    let class_offset = head.entry_class;
    let names = placed
        .iter()
        .enumerate()
        .filter(|(_, placed)| placed.entry.feature != 0)
        .map(|(index, placed)| {
            let header = class_offset.filter(|_| index == 0);
            super::FeatureReferenceName {
                feature_id: placed.entry.feature,
                name_bytes: placed.entry.name.to_vec(),
                own_reference_id: placed.entry.entity,
                reference_type: placed.entry.kind,
                header_class: header.and_then(|_| head.class.checked_add(1)),
                offset: header.unwrap_or(placed.start),
            }
        })
        .collect();
    Some((names, end))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchLoops {
    pub(crate) feature: u32,
    pub(crate) loops: Vec<u32>,
    pub(crate) curves: Vec<u32>,
}

pub(crate) fn sketch_loops(entries: &[Entry<'_>]) -> Option<SketchLoops> {
    let mut result = None::<SketchLoops>;
    for entry in entries
        .iter()
        .filter(|entry| matches!(entry.kind, 180 | 62))
    {
        let loops = result.get_or_insert_with(|| SketchLoops {
            feature: entry.feature,
            loops: Vec::new(),
            curves: Vec::new(),
        });
        let (ids, attribute) = if entry.kind == 180 {
            (&mut loops.loops, 0)
        } else {
            (&mut loops.curves, 8)
        };
        if loops.feature != entry.feature
            || entry.attribute != attribute
            || ids.contains(&entry.entity)
        {
            return None;
        }
        ids.push(entry.entity);
    }
    result.filter(|loops| !loops.loops.is_empty() && !loops.curves.is_empty())
}
