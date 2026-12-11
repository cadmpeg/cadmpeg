// SPDX-License-Identifier: Apache-2.0
//! The OLE property-set streams of a scene (§1.4).

use std::collections::BTreeMap;

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{bounded_len, u64_from_index, DecodeContext, View};
use cadmpeg_core::text::{attribute_text_checked, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::layout::{
    property_set_dictionary_entry as dictionary_entry,
    property_set_property_entry as property_entry, property_set_section_entry as section_entry,
    property_set_section_header as section_header, property_set_stream_header as stream_header,
    property_set_value_header as value_header,
};
use crate::loss::IronCadLossCode;

/// The stream that holds the summary-information property set.
pub(crate) const SUMMARY_INFORMATION: &str = "\u{5}SummaryInformation";

/// The stream that holds the document-summary and user-defined property sets.
pub(crate) const DOCUMENT_SUMMARY_INFORMATION: &str = "\u{5}DocumentSummaryInformation";

/// `F29F85E0-4FF9-1068-AB91-08002B27B3D9`, in stored byte order.
const SUMMARY: [u8; 16] = [
    0xe0, 0x85, 0x9f, 0xf2, 0xf9, 0x4f, 0x68, 0x10, 0xab, 0x91, 0x08, 0x00, 0x2b, 0x27, 0xb3, 0xd9,
];

/// `D5CDD502-2E9C-101B-9397-08002B2CF9AE`, in stored byte order.
const DOCUMENT_SUMMARY: [u8; 16] = [
    0x02, 0xd5, 0xcd, 0xd5, 0x9c, 0x2e, 0x1b, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2b, 0x2c, 0xf9, 0xae,
];

/// `D5CDD505-2E9C-101B-9397-08002B2CF9AE`, in stored byte order.
const USER_DEFINED: [u8; 16] = [
    0x05, 0xd5, 0xcd, 0xd5, 0x9c, 0x2e, 0x1b, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2b, 0x2c, 0xf9, 0xae,
];

const PID_DICTIONARY: u32 = 0;
const PID_CODE_PAGE: u32 = 1;
const PID_LOCALE: u32 = 0x8000_0000;
const PID_LAST_AUTHOR: u32 = 8;

/// The code page under which the dictionary names are UTF-16LE.
const CODE_PAGE_UTF16: i16 = 1200;

const VT_I2: u16 = 0x0002;
const VT_UI4: u16 = 0x0013;
const VT_LPWSTR: u16 = 0x001f;
const VT_FILETIME: u16 = 0x0040;

/// The user-defined properties that §1.4 lists: the stored name, the type,
/// and the attribute key.
const USER_PROPERTIES: [(&str, u16, &str); 8] = [
    ("Created Date", VT_FILETIME, "created_filetime"),
    ("Last Saved Date", VT_FILETIME, "last_saved_filetime"),
    ("Last Saved In", VT_LPWSTR, "last_saved_in"),
    ("DocumentVersion", VT_LPWSTR, "document_version"),
    ("ShapeVersion", VT_LPWSTR, "shape_version"),
    ("TreeShapeVersion", VT_LPWSTR, "tree_shape_version"),
    ("File Name", VT_LPWSTR, "file_name"),
    ("File Name With Full Path", VT_LPWSTR, "file_path"),
];

/// The most `ironcad/property.unread` notes that name a part of one stream.
const UNREAD_NOTES: usize = 32;

/// The most characters of a property name that a note shows.
const NOTE_NAME_CHARS: usize = 64;

/// What one property-set stream states.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Properties {
    /// The source attributes, by key, in stored order, then `locale`.
    pub(crate) attributes: Vec<(&'static str, String)>,
    /// One clause for each of the first `UNREAD_NOTES` parts of the stream
    /// that are not read.
    pub(crate) unread: Vec<String>,
    /// The number of other parts of the stream that are not read.
    pub(crate) unread_more: usize,
}

impl Properties {
    /// Records the clause of a part that is not read, or counts the part once
    /// `UNREAD_NOTES` clauses are recorded.
    fn skip(&mut self, clause: impl FnOnce() -> String) {
        if self.unread.len() < UNREAD_NOTES {
            self.unread.push(clause());
        } else {
            self.unread_more += 1;
        }
    }
}

/// The reason a property-set stream or a section does not read.
pub(crate) type Refusal = &'static str;

/// One stored property value of a type that §1.4 lists.
enum Value {
    I2(i16),
    Ui4(u32),
    Text(String),
    FileTime(u64),
}

impl Value {
    fn text(self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text),
            Self::FileTime(ticks) => Some(ticks.to_string()),
            Self::Ui4(value) => Some(value.to_string()),
            Self::I2(_) => None,
        }
    }
}

/// The window of `view` from `start` to `end`, relative to its first byte.
fn within(view: View<'_>, start: u64, end: u64) -> Option<View<'_>> {
    let start = view.start().checked_add(usize::try_from(start).ok()?)?;
    let end = view.start().checked_add(usize::try_from(end).ok()?)?;
    view.child(start, end)
}

fn u16_at(view: View<'_>, offset: u64) -> Result<u16, Refusal> {
    let mut field = within(view, offset, offset + 2).ok_or(TRUNCATED)?;
    field.req_u16_le().map_err(|_| TRUNCATED)
}

fn u32_at(view: View<'_>, offset: u64) -> Result<u32, Refusal> {
    let mut field = within(view, offset, offset + 4).ok_or(TRUNCATED)?;
    field.req_u32_le().map_err(|_| TRUNCATED)
}

/// The `u16` at `offset` of the fixed record `record`.
fn field_u16(record: View<'_>, offset: usize) -> Result<u16, Refusal> {
    u16_at(record, u64_from_index(offset))
}

/// The `u32` at `offset` of the fixed record `record`.
fn field_u32(record: View<'_>, offset: usize) -> Result<u32, Refusal> {
    u32_at(record, u64_from_index(offset))
}

const TRUNCATED: Refusal = "a field lies outside the stream or its section";

/// The refusal of a stream whose strings the retained-byte budget left by the
/// scene cannot hold.
pub(crate) const OVER_BUDGET: Refusal =
    "the retained_bytes budget left by the scene cannot hold its properties";

/// Reads the UTF-16 string of `count` code units at the cursor of `view`,
/// without its terminating NUL, after taking its stored byte length from the
/// `left` bytes that the strings of the stream may still take.
fn utf16(view: &mut View<'_>, count: u32, left: &mut u64) -> Result<String, Refusal> {
    let units = bounded_len(u64::from(count), 2, view.remaining()).ok_or(TRUNCATED)?;
    let bytes = u64_from_index(units).checked_mul(2).ok_or(TRUNCATED)?;
    *left = left.checked_sub(bytes).ok_or(OVER_BUDGET)?;
    let mut text = Vec::with_capacity(units);
    for _ in 0..units {
        text.push(view.req_u16_le().map_err(|_| TRUNCATED)?);
    }
    if text.pop() != Some(0) {
        return Err("a string does not end with a NUL code unit");
    }
    String::from_utf16(&text).map_err(|_| "a string is not valid UTF-16")
}

/// The type of the property value at `offset` of `section`.
fn kind(section: View<'_>, offset: u64) -> Result<u16, Refusal> {
    let header =
        within(section, offset, offset + u64_from_index(value_header::LEN)).ok_or(TRUNCATED)?;
    field_u16(header, value_header::TYPE)
}

/// The value of type `kind` of the property at `offset` of `section`, or
/// `None` for a type that §1.4 does not list. A string takes its stored byte
/// length from `left`.
fn value(
    section: View<'_>,
    offset: u64,
    kind: u16,
    left: &mut u64,
) -> Result<Option<Value>, Refusal> {
    let start = offset + u64_from_index(value_header::LEN);
    Ok(Some(match kind {
        VT_I2 => {
            let mut field = within(section, start, start + 2).ok_or(TRUNCATED)?;
            Value::I2(field.req_i16_le().map_err(|_| TRUNCATED)?)
        }
        VT_UI4 => Value::Ui4(u32_at(section, start)?),
        VT_FILETIME => Value::FileTime(
            u64::from(u32_at(section, start)?) | (u64::from(u32_at(section, start + 4)?) << 32),
        ),
        VT_LPWSTR => {
            let mut rest = within(
                section,
                start,
                u64_from_index(section.end() - section.start()),
            )
            .ok_or(TRUNCATED)?;
            let count = rest.req_u32_le().map_err(|_| TRUNCATED)?;
            Value::Text(utf16(&mut rest, count, left)?)
        }
        _ => return Ok(None),
    }))
}

/// The name of each property identifier of the dictionary at `offset` of
/// `section`, or `None` for an identifier that the dictionary names more than
/// once, up to the first entry that does not read, and the reason that entry
/// does not read.
fn dictionary(
    section: View<'_>,
    offset: u64,
    left: &mut u64,
) -> (BTreeMap<u32, Option<String>>, Option<Refusal>) {
    let mut names = BTreeMap::new();
    let refusal = dictionary_entries(section, offset, &mut names, left).err();
    (names, refusal)
}

fn dictionary_entries(
    section: View<'_>,
    offset: u64,
    names: &mut BTreeMap<u32, Option<String>>,
    left: &mut u64,
) -> Result<(), Refusal> {
    let mut view = within(
        section,
        offset,
        u64_from_index(section.end() - section.start()),
    )
    .ok_or(TRUNCATED)?;
    let count = view.req_u32_le().map_err(|_| TRUNCATED)?;
    let entries = view
        .counted(u64::from(count), dictionary_entry::LEN)
        .ok_or("the dictionary lies outside its section")?
        .get();
    for _ in 0..entries {
        let prefix = view
            .req_take_child(dictionary_entry::LEN)
            .map_err(|_| TRUNCATED)?;
        let id = field_u32(prefix, dictionary_entry::PROPERTY_ID)?;
        let length = field_u32(prefix, dictionary_entry::NAME_LENGTH)?;
        let name = utf16(&mut view, length, left)?;
        let padding = (length % 2) * 2;
        view.req_take(usize::try_from(padding).map_err(|_| TRUNCATED)?)
            .map_err(|_| TRUNCATED)?;
        names
            .entry(id)
            .and_modify(|stated: &mut Option<String>| *stated = None)
            .or_insert(Some(name));
    }
    Ok(())
}

/// The name that §1.4 gives the property set of `fmtid`.
fn set_name(fmtid: [u8; 16]) -> Option<&'static str> {
    match fmtid {
        SUMMARY => Some("summary-information"),
        DOCUMENT_SUMMARY => Some("document-summary"),
        USER_DEFINED => Some("user-defined"),
        _ => None,
    }
}

/// The format identifier of the section entry `entry`, in the canonical GUID
/// form.
fn guid(entry: View<'_>) -> Result<String, Refusal> {
    let mut fields = entry;
    fields.skip(section_entry::FMTID).ok_or(TRUNCATED)?;
    let data1 = fields.req_u32_le().map_err(|_| TRUNCATED)?;
    let data2 = fields.req_u16_le().map_err(|_| TRUNCATED)?;
    let data3 = fields.req_u16_le().map_err(|_| TRUNCATED)?;
    let [d0, d1, d2, d3, d4, d5, d6, d7] = fields.array().ok_or(TRUNCATED)?;
    Ok(format!(
        "{data1:08X}-{data2:04X}-{data3:04X}-{d0:02X}{d1:02X}-\
         {d2:02X}{d3:02X}{d4:02X}{d5:02X}{d6:02X}{d7:02X}"
    ))
}

/// Reads one property-set stream, whose sets §1.4 gives as `sets`, into the
/// attributes that §1.4 lists. Its dictionary names and listed strings take
/// at most `available` bytes; a stream that needs more is refused with
/// [`OVER_BUDGET`] before the string that does not fit is allocated.
pub(crate) fn read(
    stream: View<'_>,
    sets: &[[u8; 16]],
    available: u64,
) -> Result<Properties, Refusal> {
    let mut left = available;
    let mut cursor = stream;
    let header = cursor
        .req_take_child(stream_header::LEN)
        .map_err(|_| "the stream is shorter than the 28-byte property-set header")?;
    if field_u16(header, stream_header::BYTE_ORDER)? != stream_header::BYTE_ORDER_VALUE {
        return Err("the byte-order mark is not FFFE");
    }
    let count = field_u32(header, stream_header::SECTION_COUNT)?;
    let sections = cursor
        .counted(u64::from(count), section_entry::LEN)
        .ok_or("the section list lies outside the stream")?
        .get();
    let mut properties = Properties::default();
    let mut locale = None;
    let mut read_sets = Vec::new();
    for _ in 0..sections {
        let entry = cursor
            .req_take_child(section_entry::LEN)
            .map_err(|_| TRUNCATED)?;
        let mut fmtid = entry;
        fmtid.skip(section_entry::FMTID).ok_or(TRUNCATED)?;
        let fmtid: [u8; 16] = fmtid.array().ok_or(TRUNCATED)?;
        let Some(set) = set_name(fmtid) else {
            let fmtid = guid(entry)?;
            properties.skip(|| format!("the section of format identifier {fmtid} is not read"));
            continue;
        };
        if !sets.contains(&fmtid) {
            properties.skip(|| format!("a {set} section in this stream is not read"));
            continue;
        }
        if read_sets.contains(&set) {
            properties.skip(|| format!("a repeated {set} section is not read"));
            continue;
        }
        let offset = u64::from(field_u32(entry, section_entry::SECTION_OFFSET)?);
        let read = u32_at(stream, offset + u64_from_index(section_header::SIZE))
            .and_then(|size| {
                within(stream, offset, offset + u64::from(size))
                    .ok_or("the section lies outside the stream")
            })
            .and_then(|section| {
                section_properties(section, fmtid, set, &mut locale, &mut properties, &mut left)
            });
        match read {
            Ok(()) => read_sets.push(set),
            Err(OVER_BUDGET) => return Err(OVER_BUDGET),
            Err(refusal) => properties.skip(|| {
                format!("a {set} section does not read ({refusal}); its properties are not read")
            }),
        }
    }
    if let Some(locale) = locale {
        properties.attributes.push(("locale", locale.to_string()));
    }
    Ok(properties)
}

/// The property entries of `section`, each identifier once, in stored order,
/// and the number of entries that repeat an earlier identifier. Of the entries
/// of one identifier, the first whose value type reads is kept.
fn entries(section: View<'_>) -> Result<(Vec<(u32, u64)>, usize), Refusal> {
    let mut entries = section;
    let header = entries
        .req_take_child(section_header::LEN)
        .map_err(|_| TRUNCATED)?;
    let count = field_u32(header, section_header::PROPERTY_COUNT)?;
    let count = entries
        .counted(u64::from(count), property_entry::LEN)
        .ok_or("the property list lies outside its section")?
        .get();
    let mut stored: Vec<(u32, u64)> = Vec::with_capacity(count);
    let mut seen = BTreeMap::new();
    let mut repeated = 0;
    for _ in 0..count {
        let entry = entries
            .req_take_child(property_entry::LEN)
            .map_err(|_| TRUNCATED)?;
        let id = field_u32(entry, property_entry::PROPERTY_ID)?;
        let offset = u64::from(field_u32(entry, property_entry::VALUE_OFFSET)?);
        match seen.get(&id) {
            None => {
                seen.insert(id, stored.len());
                stored.push((id, offset));
            }
            Some(&index) => {
                repeated += 1;
                if let Some(kept) = stored.get_mut(index) {
                    if kind(section, kept.1).is_err() && kind(section, offset).is_ok() {
                        kept.1 = offset;
                    }
                }
            }
        }
    }
    Ok((stored, repeated))
}

/// Reads the properties of the section of set `set` into `properties`.
fn section_properties(
    section: View<'_>,
    fmtid: [u8; 16],
    set: &str,
    locale: &mut Option<u32>,
    properties: &mut Properties,
    left: &mut u64,
) -> Result<(), Refusal> {
    let (stored, repeated) = entries(section)?;
    if repeated > 0 {
        properties.skip(|| {
            format!(
                "the {set} section repeats a property identifier in {repeated} later entries, \
             which are not read"
            )
        });
    }
    let offset_of = |wanted: u32| {
        stored
            .iter()
            .find(|(id, _)| *id == wanted)
            .map(|(_, offset)| *offset)
    };
    let code_page = match offset_of(PID_CODE_PAGE).map(|offset| {
        kind(section, offset).and_then(|kind| match kind {
            VT_I2 => value(section, offset, kind, left),
            _ => Ok(None),
        })
    }) {
        None => None,
        Some(Ok(Some(Value::I2(code_page)))) => Some(code_page),
        Some(Ok(_)) => {
            properties.skip(|| {
                format!("the code page of the {set} section has another type and is not read")
            });
            None
        }
        Some(Err(refusal)) => {
            properties
                .skip(|| format!("the code page of the {set} section is not read: {refusal}"));
            None
        }
    };
    let names = match offset_of(PID_DICTIONARY) {
        None => BTreeMap::new(),
        Some(_) if code_page != Some(CODE_PAGE_UTF16) => {
            properties.skip(|| {
                format!(
                    "the dictionary of the {set} section, which does not state code page 1200, is \
                 not read"
                )
            });
            BTreeMap::new()
        }
        Some(offset) => {
            let (names, refusal) = dictionary(section, offset, left);
            if refusal == Some(OVER_BUDGET) {
                return Err(OVER_BUDGET);
            }
            if let Some(refusal) = refusal {
                properties.skip(|| {
                    format!(
                    "the dictionary of the {set} section is not read from the first entry that \
                     does not read: {refusal}"
                )
                });
            }
            names
        }
    };
    let mut stated: Vec<&str> = Vec::new();
    for (id, offset) in stored {
        if id == PID_DICTIONARY || id == PID_CODE_PAGE {
            continue;
        }
        let kind = match kind(section, offset) {
            Ok(kind) => kind,
            Err(refusal) => {
                properties.skip(|| format!("{set} property {id:#x} is not read: {refusal}"));
                continue;
            }
        };
        if id == PID_LOCALE {
            let locale_value = match kind {
                VT_UI4 => value(section, offset, kind, left),
                _ => Ok(None),
            };
            let stated_locale = match (kind, locale_value) {
                (VT_UI4, Ok(Some(Value::Ui4(stated)))) => stated,
                (VT_UI4, Err(refusal)) => {
                    properties.skip(|| format!("the locale property is not read: {refusal}"));
                    continue;
                }
                _ => {
                    properties
                        .skip(|| format!("the locale property of type {kind:#06x} is not read"));
                    continue;
                }
            };
            match *locale {
                None => *locale = Some(stated_locale),
                Some(first) if first == stated_locale => {}
                Some(_) => properties.skip(|| {
                    "a locale that differs from the first stated locale is not read".into()
                }),
            }
            continue;
        }
        let name = names.get(&id);
        let listed = if matches!(name, Some(None)) {
            None
        } else if fmtid == SUMMARY && id == PID_LAST_AUTHOR {
            (kind == VT_LPWSTR).then_some("last_author")
        } else if fmtid == USER_DEFINED {
            name.and_then(Option::as_deref)
                .and_then(|name| {
                    USER_PROPERTIES.iter().find(|(listed, listed_kind, _)| {
                        listed.eq_ignore_ascii_case(name) && *listed_kind == kind
                    })
                })
                .map(|(_, _, key)| *key)
        } else {
            None
        };
        let described = describe(set, id, kind, name);
        let Some(key) = listed else {
            properties.skip(|| format!("{described} is not read"));
            continue;
        };
        if stated.contains(&key) {
            properties.skip(|| {
                format!(
                    "{described}, whose name an earlier property of the section has, is not read"
                )
            });
            continue;
        }
        stated.push(key);
        match value(section, offset, kind, left) {
            Ok(value) => {
                if let Some(text) = value.and_then(Value::text) {
                    properties.attributes.push((key, text));
                }
            }
            Err(OVER_BUDGET) => return Err(OVER_BUDGET),
            Err(refusal) => properties.skip(|| format!("{described} is not read: {refusal}")),
        }
    }
    Ok(())
}

/// Names the property `id` of type `kind` of set `set` by its dictionary
/// name.
fn describe(set: &str, id: u32, kind: u16, name: Option<&Option<String>>) -> String {
    match name {
        Some(Some(name)) => format!("{set} property `{}` of type {kind:#06x}", shown(name)),
        Some(None) => format!(
            "{set} property {id:#x} of type {kind:#06x}, which the dictionary names more than once,"
        ),
        None => format!("{set} property {id:#x} of type {kind:#06x}"),
    }
}

/// The first `NOTE_NAME_CHARS` characters of `name`, followed by `...` when
/// `name` is longer.
fn shown(name: &str) -> String {
    match name.char_indices().nth(NOTE_NAME_CHARS) {
        Some((end, _)) => format!("{}...", name.get(..end).unwrap_or_default()),
        None => name.to_owned(),
    }
}

/// The first `UNREAD_NOTES` of `notes` for stream `name`, then one note that
/// counts the other parts that are not read, `more` of them beyond `notes`.
fn capped(name: &str, mut notes: Vec<LossNote>, more: usize) -> Vec<LossNote> {
    let beyond = notes.len().max(UNREAD_NOTES) - UNREAD_NOTES;
    notes.truncate(UNREAD_NOTES);
    let more = more + beyond;
    if more > 0 {
        notes.push(IronCadLossCode::PropertyUnread.note(format!(
            "stream `{name}`: parts not read beyond these notes: {more}"
        )));
    }
    notes
}

/// States the attributes of both property-set streams on the source of `ir`,
/// in stream order, and charges what each stream holds that §1.4 does not
/// list.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(source) = ir.source.as_mut() else {
        return Ok(());
    };
    for (name, sets) in [
        (SUMMARY_INFORMATION, &[SUMMARY][..]),
        (
            DOCUMENT_SUMMARY_INFORMATION,
            &[DOCUMENT_SUMMARY, USER_DEFINED][..],
        ),
    ] {
        project_stream(ctx, snapshot, name, sets, &mut source.attributes, losses)?;
    }
    Ok(())
}

/// States the attributes of the property-set stream `name`, whose sets §1.4
/// gives as `sets`, that no earlier stream states, after the budget admits
/// their text.
fn project_stream(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    name: &str,
    sets: &[[u8; 16]],
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(entry) = snapshot.stream(name) else {
        return Ok(());
    };
    let length = entry.logical_size();
    if length == 0 || entry.chain_error().is_some() {
        return Ok(());
    }
    let pending = |reason: &str| {
        IronCadLossCode::SceneStreamsPending.note(format!(
            "stream `{name}` of {length} bytes is not decoded: {reason}"
        ))
    };
    let stream = match ctx.run_part(|| snapshot.open_part(ctx, entry))? {
        Ok(stream) => stream,
        Err(error) => {
            losses.push(pending(&format!("the stream does not open ({error})")));
            return Ok(());
        }
    };
    let properties = match read(stream, sets, ctx.retained_bytes_available()) {
        Ok(properties) => properties,
        Err(refusal) => {
            losses.push(pending(refusal));
            return Ok(());
        }
    };
    let more = properties.unread_more;
    let (mut admitted, notes) = select(name, properties, attributes);
    let mut notes = capped(name, notes, more);
    let bytes = admitted.iter().try_fold(0_u64, |total, (key, value)| {
        total
            .checked_add(u64_from_index(key.as_str().len()))?
            .checked_add(u64_from_index(value.len()))
    });
    let Some(bytes) = bytes else {
        losses.push(pending("the byte length of its properties overflows"));
        return Ok(());
    };
    if let Err(limit) = ctx.admit_optional(bytes, 0, "admit IronCAD document properties") {
        losses.push(pending(&format!(
            "the {} budget left by the scene cannot hold its properties",
            limit.dimension.as_str()
        )));
        return Ok(());
    }
    attributes.append(&mut admitted);
    losses.append(&mut notes);
    Ok(())
}

/// The attributes of `properties`, read from stream `name`, that `attributes`
/// does not already state, and the notes for each value that is not stated.
fn select(
    name: &str,
    properties: Properties,
    attributes: &BTreeMap<NonBlankString, String>,
) -> (BTreeMap<NonBlankString, String>, Vec<LossNote>) {
    let unread =
        |what: String| IronCadLossCode::PropertyUnread.note(format!("stream `{name}`: {what}"));
    let mut notes: Vec<LossNote> = properties.unread.into_iter().map(unread).collect();
    let mut admitted = BTreeMap::new();
    for (key, stored) in properties.attributes {
        let Some(key) = NonBlankString::new(key) else {
            continue;
        };
        let (value, removed) = attribute_text_checked(&stored);
        if removed {
            notes.push(IronCadLossCode::PropertyUnread.note(format!(
                "stream `{name}`: the control characters in the value of `{key}` are not read"
            )));
        }
        let Some(value) = value else {
            notes.push(unread(format!("the blank value of `{key}` is not read")));
            continue;
        };
        match attributes.get(&key).or_else(|| admitted.get(&key)) {
            Some(first) if *first == value => {}
            Some(_) => notes.push(unread(format!(
                "the value of `{key}` that differs from the first stated value is not read"
            ))),
            None => {
                admitted.insert(key, value);
            }
        }
    }
    (admitted, notes)
}

#[cfg(test)]
mod tests;
