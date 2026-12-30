// SPDX-License-Identifier: Apache-2.0
//! The OLE property-set streams of a scene (§1.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_container::property_set::frame::{
    Dictionary, NamePadding, PropertyEntry, PropertySetStream, Section,
};
use cadmpeg_container::property_set::value::{
    StoredText, Value, ValueHeader, CODE_PAGE_UTF16, VT_FILETIME, VT_I2, VT_LPWSTR, VT_UI4,
};
use cadmpeg_container::property_set::{
    is_user_pid, Fault, DOCUMENT_SUMMARY_INFORMATION as DOCUMENT_SUMMARY, PID_CODE_PAGE,
    PID_DICTIONARY, PID_LOCALE, SUMMARY_INFORMATION as SUMMARY,
    USER_DEFINED_PROPERTIES as USER_DEFINED,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::{attribute_text_checked, stored_guid_text, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::container::{self, DocumentKind, Spare};
use crate::loss::IronCadLossCode;

pub(crate) const SUMMARY_INFORMATION: &str = "\u{5}SummaryInformation";

pub(crate) const DOCUMENT_SUMMARY_INFORMATION: &str = "\u{5}DocumentSummaryInformation";

const PID_TITLE: u32 = 2;
const PID_SUBJECT: u32 = 3;
const PID_AUTHOR: u32 = 4;
const PID_KEYWORDS: u32 = 5;
const PID_COMMENTS: u32 = 6;
const PID_TEMPLATE: u32 = 7;
const PID_LAST_AUTHOR: u32 = 8;
const PID_REVISION_NUMBER: u32 = 9;
const PID_CREATE_TIME: u32 = 12;
const PID_LAST_SAVE_TIME: u32 = 13;
const PID_APP_NAME: u32 = 18;

const PID_CATEGORY: u32 = 2;
const PID_MANAGER: u32 = 14;
const PID_COMPANY: u32 = 15;

const VT_I4: u16 = 0x0003;
const VT_LPSTR: u16 = 0x001e;
const CODE_PAGE_WIN1252: u16 = 1252;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Profile {
    Scene,
    Drawing,
}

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

const DRAWING_TEXT_USER_PROPERTIES: [(&str, &str); 11] = [
    ("Last Saved In", "last_saved_in"),
    ("DocumentVersion", "document_version"),
    ("ShapeVersion", "shape_version"),
    ("TreeShapeVersion", "tree_shape_version"),
    ("DrawingVersion", "drawing_version"),
    ("AppVersion", "app_version"),
    ("ApplicationVersion", "app_version"),
    ("File Name", "file_name"),
    ("File Name With Full Path", "file_path"),
    ("ReferencedScene", "referenced_scene"),
    ("LinkedScene", "referenced_scene"),
];

const UNREAD_NOTES: usize = 32;

const NOTE_NAME_CHARS: usize = 64;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Properties {
    pub(crate) attributes: Vec<(&'static str, String)>,
    pub(crate) unread: Vec<String>,
    pub(crate) unread_more: usize,
}

impl Properties {
    fn skip(&mut self, clause: impl FnOnce() -> String) {
        if self.unread.len() < UNREAD_NOTES {
            self.unread.push(clause());
        } else if let Some(next) = self.unread_more.checked_add(1) {
            self.unread_more = next;
        }
    }
}

pub(crate) type Refusal = &'static str;

pub(crate) const OVER_BUDGET: Refusal =
    "the retained_bytes budget left by the scene cannot hold its properties";

fn text(stored: StoredText<'_>, left: &mut u64) -> Result<String, Refusal> {
    let bytes = stored.view.window().len();
    *left = left.checked_sub(u64_from_index(bytes)).ok_or(OVER_BUDGET)?;
    stored.decode().map_err(Fault::reason)
}

fn kind(section: &Section<'_>, offset: u32) -> Result<u16, Fault> {
    ValueHeader::read(&mut section.value_at(offset)?).map(|header| header.type_code)
}

fn value<'a>(
    section: &Section<'a>,
    offset: u32,
    kind: u16,
    code_page: u16,
) -> Result<Value<'a>, Fault> {
    let mut cursor = section.value_at(offset)?;
    ValueHeader::read(&mut cursor)?;
    Value::read(&mut cursor, kind, code_page)
}

fn dictionary(
    section: &Section<'_>,
    offset: u32,
    code_page: u16,
    left: &mut u64,
) -> (BTreeMap<u32, Option<String>>, Option<Refusal>) {
    let mut names = BTreeMap::new();
    let refusal = dictionary_entries(section, offset, code_page, &mut names, left).err();
    (names, refusal)
}

fn dictionary_entries(
    section: &Section<'_>,
    offset: u32,
    code_page: u16,
    names: &mut BTreeMap<u32, Option<String>>,
    left: &mut u64,
) -> Result<(), Refusal> {
    let padding = if code_page == CODE_PAGE_UTF16 {
        NamePadding::Any
    } else {
        NamePadding::Packed
    };
    let entries = section
        .value_at(offset)
        .and_then(|view| Dictionary::read(view, code_page, padding))
        .map_err(Fault::reason)?;
    for entry in entries {
        let (id, name) = entry.map_err(Fault::reason)?;
        if name.view.window().is_empty() {
            return Err(Fault::Unterminated.reason());
        }
        let name = text(name, left)?;
        cadmpeg_core::decode::insert_unique(names, id, name);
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
#[cfg(test)]
pub(crate) fn read(
    stream: View<'_>,
    sets: &[[u8; 16]],
    available: u64,
) -> Result<Properties, Refusal> {
    read_profile(stream, sets, available, Profile::Scene)
}

#[cfg(test)]
pub(crate) fn read_drawing(
    stream: View<'_>,
    sets: &[[u8; 16]],
    available: u64,
) -> Result<Properties, Refusal> {
    read_profile(stream, sets, available, Profile::Drawing)
}

fn read_profile(
    stream: View<'_>,
    sets: &[[u8; 16]],
    available: u64,
    profile: Profile,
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
                    profile,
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

fn entries(section: &Section<'_>) -> (Vec<PropertyEntry>, usize) {
    let mut stored: Vec<PropertyEntry> = Vec::with_capacity(section.property_count());
    let mut seen = BTreeMap::new();
    let mut repeated = 0_usize;
    for entry in section.properties() {
        match seen.get(&entry.id) {
            None => {
                seen.insert(entry.id, stored.len());
                stored.push(entry);
            }
            Some(&index) => {
                if let Some(next) = repeated.checked_add(1) {
                    repeated = next;
                }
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

fn is_text_kind(kind: u16) -> bool {
    kind == VT_LPWSTR || kind == VT_LPSTR
}

fn drawing_listed_key(
    fmtid: [u8; 16],
    id: u32,
    kind: u16,
    name: Option<&Option<String>>,
) -> Option<&'static str> {
    if matches!(name, Some(None)) {
        return None;
    }
    if fmtid == SUMMARY {
        return match id {
            PID_TITLE if is_text_kind(kind) => Some("title"),
            PID_SUBJECT if is_text_kind(kind) => Some("subject"),
            PID_AUTHOR if is_text_kind(kind) => Some("author"),
            PID_KEYWORDS if is_text_kind(kind) => Some("keywords"),
            PID_COMMENTS if is_text_kind(kind) => Some("comments"),
            PID_TEMPLATE if is_text_kind(kind) => Some("template"),
            PID_LAST_AUTHOR if is_text_kind(kind) => Some("last_author"),
            PID_REVISION_NUMBER if is_text_kind(kind) => Some("revision_number"),
            PID_CREATE_TIME if kind == VT_FILETIME => Some("created_filetime"),
            PID_LAST_SAVE_TIME if kind == VT_FILETIME => Some("last_saved_filetime"),
            PID_APP_NAME if is_text_kind(kind) => Some("application"),
            _ => None,
        };
    }
    if fmtid == DOCUMENT_SUMMARY {
        return match id {
            PID_CATEGORY if is_text_kind(kind) => Some("category"),
            PID_MANAGER if is_text_kind(kind) => Some("manager"),
            PID_COMPANY if is_text_kind(kind) => Some("company"),
            _ => None,
        };
    }
    if fmtid == USER_DEFINED {
        let name = name.and_then(Option::as_deref)?;
        if kind == VT_FILETIME {
            return USER_PROPERTIES
                .iter()
                .find(|(listed, listed_kind, _)| {
                    *listed_kind == VT_FILETIME && listed.eq_ignore_ascii_case(name)
                })
                .map(|(_, _, key)| *key);
        }
        if is_text_kind(kind) {
            if let Some((_, key)) = DRAWING_TEXT_USER_PROPERTIES
                .iter()
                .find(|(listed, _)| listed.eq_ignore_ascii_case(name))
            {
                return Some(*key);
            }
            if name.eq_ignore_ascii_case("SceneFile") {
                return Some("referenced_scene");
            }
            if name.eq_ignore_ascii_case("SheetCount") {
                return Some("sheet_count");
            }
        }
        if matches!(kind, VT_I2 | VT_I4 | VT_UI4) && name.eq_ignore_ascii_case("SheetCount") {
            return Some("sheet_count");
        }
    }
    None
}

fn section_properties(
    section: &Section<'_>,
    fmtid: [u8; 16],
    set: &str,
    profile: Profile,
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
            VT_I2 => value(section, offset, kind, CODE_PAGE_UTF16).map(Some),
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
    let effective_code_page = match profile {
        Profile::Scene => CODE_PAGE_UTF16,
        Profile::Drawing => code_page
            .and_then(|cp| i16::try_from(cp).ok())
            .map_or(CODE_PAGE_WIN1252, i16::cast_unsigned),
    };
    let names = match offset_of(PID_DICTIONARY) {
        None => BTreeMap::new(),
        Some(_) if profile == Profile::Scene && code_page != Some(i64::from(CODE_PAGE_UTF16)) => {
            properties.skip(|| {
                format!(
                    "the dictionary of the {set} section, which does not state code page 1200, is \
                 not read"
                )
            });
            BTreeMap::new()
        }
        Some(offset) => {
            let (names, refusal) = dictionary(section, offset, effective_code_page, left);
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
            let stated_locale = match value(section, offset, kind, effective_code_page) {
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
        if !is_user_pid(id) {
            continue;
        }
        let name = names.get(&id);
        let listed = match profile {
            Profile::Scene => {
                if matches!(name, Some(None)) {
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
                }
            }
            Profile::Drawing => drawing_listed_key(fmtid, id, kind, name),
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
        let read = value(section, offset, kind, effective_code_page)
            .map_err(Fault::reason)
            .and_then(|value| match value {
                Value::Text(stored) => text(stored, left).map(Some),
                Value::Filetime(ticks) => Ok(Some(ticks.to_string())),
                Value::Signed(number) if profile == Profile::Drawing => {
                    Ok(Some(number.to_string()))
                }
                Value::Unsigned(number) if profile == Profile::Drawing => {
                    Ok(Some(number.to_string()))
                }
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

fn describe(set: &str, id: u32, kind: u16, name: Option<&Option<String>>) -> String {
    match name {
        Some(Some(name)) => format!("{set} property `{}` of type {kind:#06x}", shown(name)),
        Some(None) => format!(
            "{set} property {id:#x} of type {kind:#06x}, which the dictionary names more than once,"
        ),
        None => format!("{set} property {id:#x} of type {kind:#06x}"),
    }
}

fn shown(name: &str) -> String {
    match name.char_indices().nth(NOTE_NAME_CHARS) {
        Some((end, _)) => format!("{}...", name.get(..end).unwrap_or_default()),
        None => name.to_owned(),
    }
}

fn capped(name: &str, mut notes: Vec<LossNote>, more: usize) -> Vec<LossNote> {
    let beyond = notes.get(UNREAD_NOTES..).map_or(0, <[LossNote]>::len);
    notes.truncate(UNREAD_NOTES);
    let count = match more.checked_add(beyond) {
        Some(0) => return notes,
        Some(total) => total.to_string(),
        None => "overflow".to_owned(),
    };
    notes.push(IronCadLossCode::PropertyUnread.note(format!(
        "stream `{name}`: parts not read beyond these notes: {count}"
    )));
    notes
}

/// States the attributes of both property-set streams on the source of `ir`,
/// in stream order, and charges what each stream holds that §1.4 does not
/// list.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    ir: &mut CadIr,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    project_profile(ctx, snapshot, Profile::Scene, ir, spare)
}

pub(crate) fn project_drawing(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    ir: &mut CadIr,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    project_profile(ctx, snapshot, Profile::Drawing, ir, spare)
}

fn project_profile(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    profile: Profile,
    ir: &mut CadIr,
    spare: &mut Spare,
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
        project_stream(
            ctx,
            snapshot,
            name,
            sets,
            profile,
            &mut source.attributes,
            spare,
        )?;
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
    profile: Profile,
    attributes: &mut BTreeMap<NonBlankString, String>,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    let kind = match profile {
        Profile::Scene => DocumentKind::Scene,
        Profile::Drawing => DocumentKind::Drawing,
    };
    let notes = container::spare_stream_for(ctx, snapshot, name, kind, spare, |stream| {
        let properties = match read_profile(stream, sets, ctx.retained_bytes_available(), profile) {
            Ok(properties) => properties,
            Err(refusal) => return Ok(Err(refusal.to_owned())),
        };
        let more = properties.unread_more;
        let (mut admitted, notes) = select(name, properties, attributes);
        let bytes = admitted.iter().try_fold(0_u64, |total, (key, value)| {
            total
                .checked_add(u64_from_index(key.as_str().len()))?
                .checked_add(u64_from_index(value.len()))
        });
        let Some(bytes) = bytes else {
            return Ok(Err("the byte length of its properties overflows".to_owned()));
        };
        if let Err(limit) = ctx.admit_optional(bytes, 0, "admit IronCAD document properties") {
            return Ok(Err(container::unheld(&limit, "its properties")));
        }
        attributes.append(&mut admitted);
        Ok(Ok(capped(name, notes, more)))
    })?;
    spare.losses.extend(notes.into_iter().flatten());
    Ok(())
}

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
