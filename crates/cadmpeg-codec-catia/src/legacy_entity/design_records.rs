// SPDX-License-Identifier: Apache-2.0
//! Design records of a legacy identity run: the run's string table, the class
//! and tag of each record, and the values its fields store.

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;

use super::stream_form::{short_text, ByteOrder, StreamForm, OPENING_CLASS, UNNAMED};
use super::LegacyEntityRun;

pub(crate) mod object_records;

use object_records::{framed, DisplayProperty, ObjectRecord, StoredTypes};

/// Entries that one table byte selects.
const BYTE_ENTRIES: u32 = 0xfd - 0x34 + 1;

const REAL: u8 = 0x07;
const OCTETS: u8 = 0x0a;
const TEXT: u8 = 0x12;
/// A text that holds a serialized value.
const PACKED_TEXT: u8 = 0x1d;
/// The stored identity of an entity.
const IDENTITY: u8 = 0x18;
/// Value kinds of a schema field.
const KINDS: [u8; 10] = [
    REAL,
    0x08,
    OCTETS,
    0x0b,
    TEXT,
    0x17,
    IDENTITY,
    0x1a,
    INTEGER,
    PACKED_TEXT,
];
const INTEGER: u8 = 0x1c;
const BOOLEAN: u8 = 0x08;
/// The type of a dimensionless real.
pub(crate) const PLAIN_REAL: u8 = 0x88;
/// The type of a value of a named enumeration, or a Boolean.
pub(crate) const ENUMERATION: u8 = 0x92;
pub(crate) const STRING: u8 = 0x93;
/// The type of a real of a named quantity.
pub(crate) const QUANTITY: u8 = 0x96;
pub(crate) const PLAIN_INTEGER: u8 = 0x9d;
/// Types of a descriptor that stores no byte after its type.
const BARE_DESCRIPTORS: [u8; 8] = [
    PLAIN_REAL,
    ENUMERATION,
    STRING,
    QUANTITY,
    0x97,
    0x98,
    0x99,
    PLAIN_INTEGER,
];
/// The type of a descriptor that stores no type name.
const UNNAMED_TYPE: u8 = 0x81;
const LIST_FLAG: u8 = 0x20;
/// The bytes of a location node before its two names.
const NODE_LEAD: [u8; 3] = [0x82, 0x81, 0x82];
/// The most bytes in the key of a location node.
const KEY_LENGTH: u32 = 64;

/// The field of a part's root record that selects its main body.
const MAIN_BODY_ROLE: &str = "MainTool";

/// The class a record head stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordClass {
    pub(crate) name: String,
    /// Whether the head stores the text, not a table entry.
    pub(crate) literal: bool,
}

/// A text, or a reference to an entry of the string table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Name<'a> {
    Text(&'a [u8]),
    Entry {
        /// The place of the entry in the table, from zero.
        ordinal: u32,
        /// The entry, when the table of a resolved run holds one there.
        text: Option<&'a [u8]>,
    },
}

impl<'a> Name<'a> {
    fn forget_entry(&mut self) {
        if let Self::Entry { text, .. } = self {
            *text = None;
        }
    }

    pub(crate) fn bytes(self) -> Option<&'a [u8]> {
        match self {
            Self::Text(text) => Some(text),
            Self::Entry { text, .. } => text,
        }
    }

    pub(crate) fn utf8(self) -> Option<&'a str> {
        std::str::from_utf8(self.bytes()?).ok()
    }
}

/// The value of a schema field that names no record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FieldValue<'a> {
    /// No value, or the value of a kind that the reader keeps no value of.
    Other,
    Integer(i32),
    Integers(Vec<i32>),
    Reals(Vec<f64>),
    Octets(&'a [u8]),
    Texts(Vec<Name<'a>>),
    /// The stored identity of an entity.
    Identity(&'a [u8]),
    /// A list of stored identities of entities. `None` holds the place of a
    /// local or null identity.
    Identities(Vec<Option<&'a [u8]>>),
}

/// One schema field of a record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Field<'a> {
    /// Offset of the role name.
    pub(crate) offset: usize,
    /// Offset of the first item of the value.
    pub(crate) value_offset: usize,
    pub(crate) role: Name<'a>,
    pub(crate) selector: u32,
    pub(crate) lead: u8,
    pub(crate) flags: u8,
    pub(crate) kind: u8,
    pub(crate) value: FieldValue<'a>,
    /// The bytes from the opener to the next field, descriptor, or record head.
    pub(crate) payload: &'a [u8],
}

impl<'a> Field<'a> {
    pub(crate) fn is_list(&self) -> bool {
        self.flags & LIST_FLAG != 0
    }

    /// The one value of a field that stores no list.
    pub(crate) fn scalar(&self) -> Option<Scalar<'a>> {
        if self.is_list() {
            return None;
        }
        match &self.value {
            FieldValue::Integer(value) => Some(Scalar::Integer(*value)),
            FieldValue::Reals(values) => match values.as_slice() {
                [value] => Some(Scalar::Real(*value)),
                _ => None,
            },
            FieldValue::Texts(texts) => match texts.as_slice() {
                [text] => Some(Scalar::Text(*text)),
                _ => None,
            },
            FieldValue::Other
            | FieldValue::Integers(_)
            | FieldValue::Octets(_)
            | FieldValue::Identity(_)
            | FieldValue::Identities(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Scalar<'a> {
    Real(f64),
    Integer(i32),
    Text(Name<'a>),
}

/// A typed value of a record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Typed<'a> {
    /// Offset of the descriptor.
    pub(crate) offset: usize,
    /// The type byte of the descriptor.
    pub(crate) kind: u8,
    pub(crate) type_name: Option<Name<'a>>,
    /// The value. A string can store none.
    pub(crate) value: Option<Scalar<'a>>,
}

impl<'a> Typed<'a> {
    pub(crate) fn name(&self) -> Option<&'a str> {
        self.type_name?.utf8()
    }
}

/// The key of a node of a location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NodeKey {
    None,
    Text(String),
    /// One integer or several.
    Numbers,
}

impl NodeKey {
    /// `<length:u32le> <text>`, or integers.
    pub(super) fn read(stored: &[u8]) -> Option<Self> {
        let Some(length) = View::u32_le_at(stored, 0) else {
            return stored.is_empty().then_some(Self::None);
        };
        let text = stored.get(4..)?;
        if text.is_empty() || usize::try_from(length).ok()? != text.len() {
            return Some(Self::Numbers);
        }
        String::from_utf8(text.to_vec()).ok().map(Self::Text)
    }
}

/// One record of the run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignRecord<'a> {
    pub(crate) entity_id: u32,
    /// Offset of the record's identity delimiter.
    pub(crate) offset: usize,
    pub(crate) class: Option<RecordClass>,
    /// The name in the head of a value record.
    pub(crate) value_name: Option<&'a str>,
    /// The key of the location node that a record without a name is.
    pub(crate) key: Option<NodeKey>,
    pub(crate) fields: Vec<Field<'a>>,
    pub(crate) typed: Vec<Typed<'a>>,
    /// The object record of the entity, in a resolved run whose object records
    /// close.
    pub(crate) object: Option<ObjectRecord<'a>>,
    /// The display properties of the entity, in a run whose object records all
    /// close.
    pub(crate) display: Vec<DisplayProperty<'a>>,
}

impl<'a> DesignRecord<'a> {
    pub(crate) fn field(&self, role: &str) -> Option<&Field<'a>> {
        self.fields
            .iter()
            .find(|field| field.role.bytes() == Some(role.as_bytes()))
    }

    #[cfg(test)]
    pub(crate) fn reals(&self, role: &str) -> &[f64] {
        match self.field(role).map(|field| &field.value) {
            Some(FieldValue::Reals(values)) => values,
            _ => &[],
        }
    }

    /// The one text of field `role`.
    pub(crate) fn text(&self, role: &str) -> Option<&'a str> {
        match self.field(role)?.scalar()? {
            Scalar::Text(text) => text.utf8(),
            Scalar::Real(_) | Scalar::Integer(_) => None,
        }
    }

    /// The typed value of a record that stores exactly one.
    pub(crate) fn typed(&self) -> Option<Typed<'a>> {
        match self.typed.as_slice() {
            [one] => Some(*one),
            _ => None,
        }
    }
}

/// The records of one run, in source order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignRecords<'a> {
    pub(crate) records: Vec<DesignRecord<'a>>,
    /// Whether every table reference selects an entry and no text repeats.
    pub(crate) resolved: bool,
}

impl DesignRecords<'_> {
    /// Leave the references of the heads, the fields, and the typed values
    /// without a text.
    fn forget_entries(&mut self) {
        for record in &mut self.records {
            record.class.take_if(|class| !class.literal);
            for field in &mut record.fields {
                field.role.forget_entry();
                if let FieldValue::Texts(texts) = &mut field.value {
                    texts.iter_mut().for_each(Name::forget_entry);
                }
            }
            for typed in &mut record.typed {
                if let Some(name) = &mut typed.type_name {
                    name.forget_entry();
                }
                if let Some(Scalar::Text(text)) = &mut typed.value {
                    text.forget_entry();
                }
            }
        }
    }

    /// Replace each offset by its place.
    pub(super) fn place(&mut self, place: impl Fn(usize) -> Option<usize>) -> Option<()> {
        for record in &mut self.records {
            record.offset = place(record.offset)?;
            for field in &mut record.fields {
                field.offset = place(field.offset)?;
                field.value_offset = place(field.value_offset)?;
            }
            for typed in &mut record.typed {
                typed.offset = place(typed.offset)?;
            }
        }
        Some(())
    }

    /// Whether a record of the run is the root of a part.
    pub(crate) fn hold_a_part_root(&self) -> bool {
        self.records
            .iter()
            .any(|record| record.field(MAIN_BODY_ROLE).is_some())
    }

    /// Whether a record of the run is a product definition.
    pub(crate) fn holds_product_definition(&self) -> bool {
        self.records
            .iter()
            .any(|record| is_product_definition(record))
    }

    /// Whether a record of the run is an assembly constraint.
    pub(crate) fn holds_constraint_records(&self) -> bool {
        self.records.iter().any(|record| {
            record.object.is_some()
                && record
                    .class
                    .as_ref()
                    .is_some_and(|class| matches!(class.name.as_str(), "ConstraintASM" | "AsmBloc"))
        })
    }
}

/// Whether `record` defines a product: it names itself in `_RefProduct`, or it
/// has no owner and lists `_Component`.
pub(crate) fn is_product_definition(record: &DesignRecord<'_>) -> bool {
    let Some(object) = record.object.as_ref() else {
        return false;
    };
    let own = object_records::Reference::Entity(record.entity_id);
    object
        .references("_RefProduct")
        .is_some_and(|refs| refs.first() == Some(&own))
        || (object.owner.is_none() && object.references("_Component").is_some())
}

/// Read the records of `run`. A record's head precedes its identity delimiter,
/// so the head that ends one identity interval names the next identity.
pub(crate) fn read<'a>(data: &'a [u8], run: &LegacyEntityRun) -> DesignRecords<'a> {
    let identities = run.identities().collect::<Vec<_>>();
    let form = run
        .opening
        .and_then(|opening| StreamForm::before(data, opening))
        .unwrap_or_else(StreamForm::headerless);
    let mut table = Table::opening(&form);
    let mut records = Vec::with_capacity(identities.len());
    let mut types = StoredTypes::default();
    let mut head: Option<Head<'a>> = None;
    for (index, identity) in identities.iter().enumerate() {
        let end = identities
            .get(index + 1)
            .map_or(run.catalog_offset, |next| next.offset);
        let (base, interval) = identity
            .offset
            .checked_add(5)
            .and_then(|start| Some((start, data.get(start..end)?)))
            .unwrap_or_default();
        let (class, value_name) = head
            .take()
            .map_or((None, None), |head| (head.class, head.value_name));
        let key = (class.is_none() && value_name.is_none())
            .then(|| node_key(&form, &table, interval))
            .flatten();
        let mut record = DesignRecord {
            entity_id: identity.entity_id,
            offset: identity.offset,
            class,
            value_name,
            key,
            fields: Vec::new(),
            typed: Vec::new(),
            object: None,
            display: Vec::new(),
        };
        types.push(&form, &table, interval);
        head = Interval {
            base,
            open: None,
            bytes: interval,
            form: &form,
            table: &mut table,
            record: &mut record,
        }
        .walk();
        records.push(record);
    }
    let resolved = table.resolved;
    if resolved {
        let stored =
            object_records::read(data, run.catalog_offset, &form, &mut table, types, &records)
                .unwrap_or_default();
        for (record, object) in records.iter_mut().skip(1).zip(stored.objects) {
            record.object = Some(object);
        }
        for (record, display) in records.iter_mut().zip(stored.display) {
            record.display = display;
        }
    }
    let mut design = DesignRecords { records, resolved };
    if !design.resolved {
        design.forget_entries();
    }
    design
}

struct Head<'a> {
    class: Option<RecordClass>,
    value_name: Option<&'a str>,
}

/// The run's texts in order of first occurrence.
struct Table<'a> {
    order: ByteOrder,
    entries: Vec<&'a [u8]>,
    seen: BTreeSet<&'a [u8]>,
    resolved: bool,
}

impl<'a> Table<'a> {
    /// The table before the first identity: the texts of the stream header,
    /// then the class of the opening record head.
    fn opening(form: &StreamForm<'a>) -> Self {
        let mut table = Self {
            order: form.order,
            entries: Vec::new(),
            seen: BTreeSet::new(),
            resolved: true,
        };
        for text in form.texts.iter().copied().chain([OPENING_CLASS]) {
            table.intern(Name::Text(text));
        }
        table
    }

    fn intern(&mut self, name: Name<'a>) {
        match name {
            Name::Text(text) => self.resolved &= self.add(text),
            Name::Entry { text, .. } => self.resolved &= text.is_some(),
        }
    }

    /// Whether `text` is a new entry.
    fn add(&mut self, text: &'a [u8]) -> bool {
        let new = self.seen.insert(text);
        if new {
            self.entries.push(text);
        }
        new
    }

    /// Remove the entries from `length` on.
    fn truncate(&mut self, length: usize) {
        for text in self.entries.drain(length.min(self.entries.len())..) {
            self.seen.remove(text);
        }
    }

    /// A length-framed text, or a byte or wide reference to an entry.
    fn name(&self, bytes: &'a [u8], at: usize) -> Option<(Name<'a>, usize)> {
        let lead = *bytes.get(at)?;
        if lead == 0x32 {
            let ordinal = self
                .order
                .u32_at(bytes, at.checked_add(1)?)
                .filter(|ordinal| (BYTE_ENTRIES + 1..=0xffff).contains(ordinal));
            if let Some(ordinal) = ordinal {
                return Some((self.entry(ordinal - 1), at.checked_add(5)?));
            }
        }
        match lead {
            0x02..=0x33 => short_text(bytes, at).map(|(text, end)| (Name::Text(text), end)),
            0x34..=0xfd => Some((self.entry(u32::from(lead - 0x34)), at + 1)),
            _ => None,
        }
    }

    fn entry(&self, ordinal: u32) -> Name<'a> {
        Name::Entry {
            ordinal,
            text: usize::try_from(ordinal)
                .ok()
                .and_then(|index| self.entries.get(index).copied()),
        }
    }

    /// A text value: a name, a text with line breaks, or a wide text.
    fn text(&self, bytes: &'a [u8], at: usize) -> Option<(Name<'a>, usize)> {
        let lead = *bytes.get(at)?;
        if let Some(entry @ (Name::Entry { .. }, _)) = self.name(bytes, at) {
            return Some(entry);
        }
        let (start, length) = match lead {
            0 => (
                at.checked_add(5)?,
                usize::try_from(self.order.u32_at(bytes, at.checked_add(1)?)?).ok()?,
            ),
            0x02..=0x33 => (at.checked_add(1)?, usize::from(lead) - 1),
            _ => return None,
        };
        let end = start.checked_add(length)?;
        let text = bytes.get(start..end)?;
        (!text.is_empty()
            && text
                .iter()
                .all(|byte| *byte >= 0x20 || matches!(byte, b'\t' | b'\n' | b'\r')))
        .then_some((Name::Text(text), end))
    }
}

/// End of the type header `E5 <length:u32> 11 03 …` at `at`.
fn type_header(order: ByteOrder, bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&0xe5) {
        return None;
    }
    let body = at.checked_add(5)?;
    let length = order
        .u32_at(bytes, at.checked_add(1)?)
        .filter(|length| *length < 0x1_0000)?;
    if bytes.get(body..body.checked_add(2)?)? != [0x11, 0x03] {
        return None;
    }
    body.checked_add(usize::try_from(length).ok()?)
}

fn schema_identifier(text: &[u8]) -> bool {
    text.len() >= 3
        && text
            .first()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        && text
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b' ' | b'-'))
}

/// The bytes from one identity's record lead to the next identity delimiter.
struct Interval<'a, 'run> {
    /// Offset of `bytes` in the stream.
    base: usize,
    /// Start of the payload of the last field, while it is open.
    open: Option<usize>,
    bytes: &'a [u8],
    form: &'run StreamForm<'a>,
    table: &'run mut Table<'a>,
    record: &'run mut DesignRecord<'a>,
}

/// The opener of a schema field: `<selector> E8|E9 <flags> <kind>`.
struct FieldOpener {
    target: u32,
    lead: u8,
    flags: u8,
    kind: u8,
    end: usize,
}

impl<'a> Interval<'a, '_> {
    fn walk(mut self) -> Option<Head<'a>> {
        let mut at = 0usize;
        let mut unread_from = 0usize;
        while let Some(&lead) = self.bytes.get(at) {
            if let Some(end) = type_header(self.form.order, self.bytes, at) {
                (at, unread_from) = (end, end);
                continue;
            }
            if lead == UNNAMED
                && at > unread_from
                && self.bytes.get(at - 1) == Some(&0)
                && self.head_ends(at + 1)
            {
                self.close(at - 1);
                return Some(Head {
                    class: None,
                    value_name: None,
                });
            }
            let name = self.table.name(self.bytes, at);
            if let Some((name, next)) = name {
                if let Some(end) = self.field(name, at, next) {
                    (at, unread_from) = (end, end);
                    continue;
                }
                let marker = (at > unread_from)
                    .then(|| self.bytes.get(at - 1).copied())
                    .flatten();
                if matches!(marker, Some(0 | 2 | 3 | 7)) && self.head_ends(next) {
                    self.table.intern(name);
                    self.close(at - 1);
                    return Some(Head {
                        class: record_class(name, marker),
                        value_name: value_name(name, marker),
                    });
                }
                if self.marks_head(at) {
                    at += 1;
                    continue;
                }
                if let Name::Text(text) = name {
                    if marker == Some(3) || schema_identifier(text) || self.qualifier(at).is_some()
                    {
                        self.table.intern(name);
                        (at, unread_from) = (next, next);
                        continue;
                    }
                }
            } else if let Some((text, end)) = self.qualifier(at) {
                self.table.intern(Name::Text(text));
                (at, unread_from) = (end, end);
                continue;
            }
            if let Some(end) = self.descriptor(at) {
                (at, unread_from) = (end, end);
                continue;
            }
            match lead {
                0xe6 => (at, unread_from) = (at + 9, at + 9),
                0x80 => (at, unread_from) = (at + 5, at + 5),
                _ => at += 1,
            }
        }
        self.close(self.bytes.len());
        None
    }

    /// Whether the interval ends with the record head whose class ends at `at`.
    fn head_ends(&self, at: usize) -> bool {
        self.form.head_ends(self.bytes, at, self.bytes.len())
    }

    /// Whether the byte at `at` is the marker of the record head that ends the
    /// interval. It can also be the length of a text.
    fn marks_head(&self, at: usize) -> bool {
        matches!(self.bytes.get(at), Some(2 | 3 | 7))
            && self
                .table
                .name(self.bytes, at + 1)
                .is_some_and(|(_, end)| self.head_ends(end))
    }

    /// End the payload of the open field at `end`.
    fn close(&mut self, end: usize) {
        if let (Some(start), Some(field)) = (self.open.take(), self.record.fields.last_mut()) {
            field.payload = self.bytes.get(start..end).unwrap_or_default();
        }
    }

    /// The text after `FE` and before a field. It can hold control characters.
    fn qualifier(&self, at: usize) -> Option<(&'a [u8], usize)> {
        let lead = *self.bytes.get(at)?;
        if !(0x02..=0x33).contains(&lead) || self.bytes.get(at.checked_sub(1)?) != Some(&0xfe) {
            return None;
        }
        let end = at.checked_add(usize::from(lead))?;
        let text = self.bytes.get(at + 1..end)?;
        (!text.contains(&0xfe) && self.field_follows(end)).then_some((text, end))
    }

    fn field_follows(&self, at: usize) -> bool {
        self.table
            .name(self.bytes, at)
            .is_some_and(|(_, next)| self.field_opener(next).is_some())
    }

    fn field_opener(&self, at: usize) -> Option<FieldOpener> {
        let (target, open) = self.form.order.selector(self.bytes, at)?;
        let end = open.checked_add(3)?;
        let &[lead @ (0xe8 | 0xe9), flags, kind] = self.bytes.get(open..end)? else {
            return None;
        };
        KINDS.contains(&kind).then_some(FieldOpener {
            target,
            lead,
            flags,
            kind,
            end,
        })
    }

    /// `<role> <selector> E8|E9 <flags> <kind> <value>`, with the role at
    /// `start` and the selector at `at`; returns the value's end.
    fn field(&mut self, role: Name<'a>, start: usize, at: usize) -> Option<usize> {
        let FieldOpener {
            target,
            lead,
            flags,
            kind,
            end: opener_end,
        } = self.field_opener(at)?;
        self.close(start);
        self.open = Some(opener_end);
        self.table.intern(role);
        let value = opener_end + usize::from(lead == 0xe9);
        let (stored, first, end) = self.value(value, kind, flags & LIST_FLAG != 0);
        self.record.fields.push(Field {
            offset: self.base.checked_add(start)?,
            value_offset: self.base.checked_add(first)?,
            role,
            selector: target,
            lead,
            flags,
            kind,
            value: stored,
            payload: &[],
        });
        Some(end)
    }

    /// The value at `at`, the start of its first item, and its end. The end of
    /// an integer is the start of its selector.
    fn value(&mut self, at: usize, kind: u8, list: bool) -> (FieldValue<'a>, usize, usize) {
        let stored = self.bytes.get(at) == Some(&1);
        let mut at = at + usize::from(stored);
        if !matches!(kind, REAL | OCTETS | TEXT | PACKED_TEXT) {
            if !stored {
                if let Some((name, end)) = self.table.name(self.bytes, at) {
                    self.table.intern(name);
                    let identity = (kind == IDENTITY)
                        .then(|| framed(self.form.order, self.bytes, end))
                        .flatten();
                    return match identity {
                        Some((identity, end)) => (FieldValue::Identity(identity), at, end),
                        None => (FieldValue::Other, at, end),
                    };
                }
            }
            if stored && kind == IDENTITY {
                let (value, end) = self.identities(at, list);
                return (value, at, end);
            }
            let integers = (stored && matches!(kind, INTEGER | BOOLEAN))
                .then(|| self.integers(at, list))
                .flatten();
            return (integers.unwrap_or(FieldValue::Other), at, at);
        }
        let mut count = 1;
        if list || kind == OCTETS {
            match self.list_count(at) {
                Some((stored_count, start)) => (count, at) = (stored_count, start),
                None => return (FieldValue::Other, at, at),
            }
        }
        if kind == OCTETS {
            let end = usize::try_from(count)
                .ok()
                .and_then(|count| at.checked_add(count))
                .map_or(self.bytes.len(), |end| end.min(self.bytes.len()));
            let octets = self.bytes.get(at..end).unwrap_or_default();
            return (FieldValue::Octets(octets), at, end);
        }
        let first = at;
        let mut reals = Vec::new();
        let mut texts = Vec::new();
        for _ in 0..count {
            let next = match self.bytes.get(at) {
                Some(0xfe) | None => None,
                Some(_) if kind == REAL => {
                    real(self.form.order, self.bytes, at).map(|(value, end)| {
                        reals.push(value);
                        end
                    })
                }
                Some(_) => self.table.text(self.bytes, at).map(|(name, end)| {
                    self.table.intern(name);
                    texts.push(name);
                    end
                }),
            };
            let Some(next) = next else {
                break;
            };
            at = next;
        }
        let value = if kind == REAL {
            FieldValue::Reals(reals)
        } else {
            FieldValue::Texts(texts)
        };
        (value, first, at)
    }

    /// One identity or a counted list of identities (`<slot> E5 <len> <bytes>`).
    fn identities(&self, at: usize, list: bool) -> (FieldValue<'a>, usize) {
        if !list {
            return self
                .identity_item(at)
                .map_or((FieldValue::Other, at), |(identity, end)| {
                    (
                        identity.map_or(FieldValue::Other, FieldValue::Identity),
                        end,
                    )
                });
        }
        let Some((count, mut cur)) = self.list_count(at) else {
            return (FieldValue::Other, at);
        };
        let mut items = Vec::new();
        for _ in 0..count {
            let Some((identity, end)) = self.identity_item(cur) else {
                return (FieldValue::Other, at);
            };
            items.push(identity);
            cur = end;
        }
        (FieldValue::Identities(items), cur)
    }

    fn identity_item(&self, at: usize) -> Option<(Option<&'a [u8]>, usize)> {
        if self.bytes.get(at) == Some(&0xfe) {
            return Some((None, at + 1));
        }
        let (_, cur) = self.form.order.selector(self.bytes, at)?;
        if self.bytes.get(cur..cur.checked_add(3)?) == Some(&[0xe8, 0x01, 0x6f]) {
            return Some((None, cur + 3));
        }
        let (bytes, end) = framed(self.form.order, self.bytes, cur)?;
        Some((Some(bytes), end))
    }

    /// One selector, or the counted selectors of a list.
    fn integers(&self, at: usize, list: bool) -> Option<FieldValue<'a>> {
        if !list {
            let (value, _) = self.form.order.selector(self.bytes, at)?;
            return Some(FieldValue::Integer(value.cast_signed()));
        }
        let (count, mut at) = self.list_count(at)?;
        let mut values = Vec::new();
        for _ in 0..count {
            let (value, end) = self.form.order.selector(self.bytes, at)?;
            at = end;
            values.push(value.cast_signed());
        }
        Some(FieldValue::Integers(values))
    }

    /// `<count> 81`, before the items of a list.
    fn list_count(&self, at: usize) -> Option<(u32, usize)> {
        let (count, end) = self.form.order.selector(self.bytes, at)?;
        (self.bytes.get(end) == Some(&0x81)).then_some((count, end + 1))
    }

    /// `FE <selector> <type> (81|82)? (FE | <name>) <value>`; returns the
    /// value's end. The version states whether the byte after the type is
    /// stored.
    fn descriptor(&mut self, start: usize) -> Option<usize> {
        if self.bytes.get(start) != Some(&0xfe)
            || self.bytes.get(start + 1) == Some(&0x80)
            || self.field_follows(start + 1)
        {
            return None;
        }
        let (_, end) = self.form.order.selector(self.bytes, start + 1)?;
        let kind = *self.bytes.get(end)?;
        let mut at = end + 1;
        if self.form.has_descriptor_byte() {
            if !(0x81..=0xd0).contains(&kind) || !matches!(self.bytes.get(at), Some(0x81 | 0x82)) {
                return None;
            }
            at += 1;
        } else if !BARE_DESCRIPTORS.contains(&kind) {
            return None;
        }
        self.close(start);
        let mut type_name = None;
        if self.bytes.get(at) == Some(&0xfe) {
            at += 1;
        } else if kind == UNNAMED_TYPE {
            return Some(at);
        } else if let Some((name, next)) = self.table.name(self.bytes, at) {
            self.table.intern(name);
            type_name = Some(name);
            at = next;
        } else {
            return Some(at);
        }
        let mut end = at;
        let value = match kind {
            PLAIN_REAL | QUANTITY => real(self.form.order, self.bytes, at).map(|(value, next)| {
                end = next;
                Scalar::Real(value)
            }),
            ENUMERATION | PLAIN_INTEGER => self
                .form
                .order
                .selector(self.bytes, at)
                .map(|(value, _)| Scalar::Integer(value.cast_signed())),
            STRING => self.table.text(self.bytes, at).map(|(name, next)| {
                self.table.intern(name);
                end = next;
                Scalar::Text(name)
            }),
            _ => {
                if self.bytes.get(at) == Some(&0xe6) {
                    end = at + 9;
                }
                return Some(end);
            }
        };
        self.record.typed.push(Typed {
            offset: self.base.checked_add(start)?,
            kind,
            type_name,
            value,
        });
        Some(end)
    }
}

/// The key of a location node: `82 81 82 <name> <name> <count> <byte>{count}`,
/// where each byte is a selector. `bytes` follow the entity identity.
fn node_key<'a>(form: &StreamForm<'a>, table: &Table<'a>, bytes: &'a [u8]) -> Option<NodeKey> {
    let mut at = NODE_LEAD.len();
    (bytes.get(..at)? == NODE_LEAD).then_some(())?;
    for _ in 0..2 {
        at = table.name(bytes, at)?.1;
    }
    let mut selector = || {
        let (value, end) = form.order.selector(bytes, at)?;
        at = end;
        Some(value)
    };
    let count = selector().filter(|count| *count <= KEY_LENGTH)?;
    let stored = (0..count)
        .map(|_| u8::try_from(selector()?).ok())
        .collect::<Option<Vec<_>>>()?;
    NodeKey::read(&stored)
}

/// One real item: `E6 <f64>`, or one of the units `E7`, `E8`, and `E9`.
fn real(order: ByteOrder, bytes: &[u8], at: usize) -> Option<(f64, usize)> {
    let value = match bytes.get(at)? {
        0xe6 => {
            let value = f64::from_bits(order.u64_at(bytes, at.checked_add(1)?)?);
            return Some((value, at.checked_add(9)?));
        }
        0xe7 => 1.0,
        0xe8 => 0.0,
        0xe9 => -1.0,
        _ => return None,
    };
    Some((value, at.checked_add(1)?))
}

/// The name of a value record. A head after marker `02` opens one.
fn value_name(name: Name<'_>, marker: Option<u8>) -> Option<&str> {
    (marker == Some(2)).then(|| name.utf8()).flatten()
}

/// The class of a design record. A head after marker `00` opens one.
fn record_class(name: Name<'_>, marker: Option<u8>) -> Option<RecordClass> {
    if marker != Some(0) {
        return None;
    }
    let literal = matches!(name, Name::Text(_));
    let name = name.utf8()?.to_owned();
    Some(RecordClass { name, literal })
}

#[cfg(test)]
mod tests;
