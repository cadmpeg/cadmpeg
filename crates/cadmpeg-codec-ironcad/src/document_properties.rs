// SPDX-License-Identifier: Apache-2.0
//! The OLE property-set streams of a scene (§1.4).

use std::collections::BTreeMap;

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_container::property_set::frame::{
    Dictionary, NamePadding, PropertyEntry, PropertySetStream, Section,
};
use cadmpeg_container::property_set::value::{
    StoredText, Value, ValueHeader, CODE_PAGE_UTF16, VT_FILETIME, VT_I2, VT_LPWSTR, VT_UI4,
};
use cadmpeg_container::property_set::{
    Fault, DOCUMENT_SUMMARY_INFORMATION as DOCUMENT_SUMMARY, PID_CODE_PAGE, PID_DICTIONARY,
    PID_LOCALE, SUMMARY_INFORMATION as SUMMARY, USER_DEFINED_PROPERTIES as USER_DEFINED,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::{attribute_text_checked, stored_guid_text, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::loss::IronCadLossCode;

/// The stream that holds the summary-information property set.
pub(crate) const SUMMARY_INFORMATION: &str = "\u{5}SummaryInformation";

/// The stream that holds the document-summary and user-defined property sets.
pub(crate) const DOCUMENT_SUMMARY_INFORMATION: &str = "\u{5}DocumentSummaryInformation";

const PID_LAST_AUTHOR: u32 = 8;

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

/// The refusal of a stream whose strings the retained-byte budget left by the
/// scene cannot hold.
pub(crate) const OVER_BUDGET: Refusal =
    "the retained_bytes budget left by the scene cannot hold its properties";

/// The text of `stored`, after taking its stored byte length from the `left`
/// bytes that the strings of the stream may still take.
fn text(stored: StoredText<'_>, left: &mut u64) -> Result<String, Refusal> {
    let bytes = stored.view.window().len();
    *left = left.checked_sub(u64_from_index(bytes)).ok_or(OVER_BUDGET)?;
    stored.decode().map_err(Fault::reason)
}

/// The type of the property value at `offset` of `section`.
fn kind(section: &Section<'_>, offset: u32) -> Result<u16, Fault> {
    ValueHeader::read(&mut section.value_at(offset)?).map(|header| header.type_code)
}

/// The value of type `kind` of the property at `offset` of `section`.
fn value<'a>(section: &Section<'a>, offset: u32, kind: u16) -> Result<Value<'a>, Fault> {
    let mut cursor = section.value_at(offset)?;
    ValueHeader::read(&mut cursor)?;
    Value::read(&mut cursor, kind, CODE_PAGE_UTF16)
}

/// The name of each property identifier of the dictionary at `offset` of
/// `section`, or `None` for an identifier that the dictionary names more than
/// once, up to the first entry that does not read, and the reason that entry
/// does not read.
fn dictionary(
    section: &Section<'_>,
    offset: u32,
    left: &mut u64,
) -> (BTreeMap<u32, Option<String>>, Option<Refusal>) {
    let mut names = BTreeMap::new();
    let refusal = dictionary_entries(section, offset, &mut names, left).err();
    (names, refusal)
}

fn dictionary_entries(
    section: &Section<'_>,
    offset: u32,
    names: &mut BTreeMap<u32, Option<String>>,
    left: &mut u64,
) -> Result<(), Refusal> {
    let entries = section
        .value_at(offset)
        .and_then(|view| Dictionary::read(view, CODE_PAGE_UTF16, NamePadding::Any))
        .map_err(Fault::reason)?;
    for entry in entries {
        let (id, name) = entry.map_err(Fault::reason)?;
        if name.view.window().is_empty() {
            return Err(Fault::Unterminated.reason());
        }
        let name = text(name, left)?;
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
    let header = PropertySetStream::read(stream).map_err(Fault::reason)?;
    let mut properties = Properties::default();
    let mut locale = None;
    let mut read_sets = Vec::new();
    for entry in header.sections() {
        let Some(set) = set_name(entry.fmtid) else {
            properties.skip(|| {
                let fmtid = stored_guid_text(entry.fmtid).to_ascii_uppercase();
                format!("the section of format identifier {fmtid} is not read")
            });
            continue;
        };
        if !sets.contains(&entry.fmtid) {
            properties.skip(|| format!("a {set} section in this stream is not read"));
            continue;
        }
        if read_sets.contains(&set) {
            properties.skip(|| format!("a repeated {set} section is not read"));
            continue;
        }
        let read = Section::read(stream, entry.offset)
            .map_err(Fault::reason)
            .and_then(|section| {
                section_properties(
                    &section,
                    entry.fmtid,
                    set,
                    &mut locale,
                    &mut properties,
                    &mut left,
                )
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
fn entries(section: &Section<'_>) -> (Vec<PropertyEntry>, usize) {
    let mut stored: Vec<PropertyEntry> = Vec::with_capacity(section.property_count());
    let mut seen = BTreeMap::new();
    let mut repeated = 0;
    for entry in section.properties() {
        match seen.get(&entry.id) {
            None => {
                seen.insert(entry.id, stored.len());
                stored.push(entry);
            }
            Some(&index) => {
                repeated += 1;
                if let Some(kept) = stored.get_mut(index) {
                    if kind(section, kept.offset).is_err() && kind(section, entry.offset).is_ok() {
                        kept.offset = entry.offset;
                    }
                }
            }
        }
    }
    (stored, repeated)
}

/// Reads the properties of the section of set `set` into `properties`.
fn section_properties(
    section: &Section<'_>,
    fmtid: [u8; 16],
    set: &str,
    locale: &mut Option<u64>,
    properties: &mut Properties,
    left: &mut u64,
) -> Result<(), Refusal> {
    let (stored, repeated) = entries(section);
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
            .find(|entry| entry.id == wanted)
            .map(|entry| entry.offset)
    };
    let code_page = match offset_of(PID_CODE_PAGE).map(|offset| {
        kind(section, offset).and_then(|kind| match kind {
            VT_I2 => value(section, offset, kind).map(Some),
            _ => Ok(None),
        })
    }) {
        None => None,
        Some(Ok(Some(Value::Signed(code_page)))) => Some(code_page),
        Some(Ok(_)) => {
            properties.skip(|| {
                format!("the code page of the {set} section has another type and is not read")
            });
            None
        }
        Some(Err(fault)) => {
            let reason = fault.reason();
            properties.skip(|| format!("the code page of the {set} section is not read: {reason}"));
            None
        }
    };
    let names = match offset_of(PID_DICTIONARY) {
        None => BTreeMap::new(),
        Some(_) if code_page != Some(i64::from(CODE_PAGE_UTF16)) => {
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
    for PropertyEntry { id, offset } in stored {
        if id == PID_DICTIONARY || id == PID_CODE_PAGE {
            continue;
        }
        let kind = match kind(section, offset) {
            Ok(kind) => kind,
            Err(fault) => {
                let reason = fault.reason();
                properties.skip(|| format!("{set} property {id:#x} is not read: {reason}"));
                continue;
            }
        };
        if id == PID_LOCALE {
            if kind != VT_UI4 {
                properties.skip(|| format!("the locale property of type {kind:#06x} is not read"));
                continue;
            }
            let stated_locale = match value(section, offset, kind) {
                Ok(Value::Unsigned(stated)) => stated,
                Ok(_) => continue,
                Err(fault) => {
                    let reason = fault.reason();
                    properties.skip(|| format!("the locale property is not read: {reason}"));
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
        let read = value(section, offset, kind)
            .map_err(Fault::reason)
            .and_then(|value| match value {
                Value::Text(stored) => text(stored, left).map(Some),
                Value::Filetime(ticks) => Ok(Some(ticks.to_string())),
                _ => Ok(None),
            });
        match read {
            Ok(value) => properties
                .attributes
                .extend(value.map(|value| (key, value))),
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
