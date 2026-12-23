// SPDX-License-Identifier: Apache-2.0
//! Object records of a legacy run (`docs/formats/catia.md` §7.1): the type, the
//! prototype, the owner, and the references of each entity, after the catalog
//! opener that closes the run, and then the display properties of each entity.

use std::collections::{BTreeSet, HashSet};

use cadmpeg_core::decode::WorkBudget;

use super::super::stream_form::{ByteOrder, StreamForm};
use super::super::{CATALOG_OPEN, SCHEMA_PROGRAM_PREFIX};
use super::{DesignRecord, Table};

/// The name in the catalog opener, an entry of the string table.
const CATALOG_NAME: &[u8] = b"CATCatalogManager";

const NULL: u8 = 0xfe;
const LINK: u8 = 0xe5;
const WIDE_TYPE: u8 = 0xfd;
const MEMBER: u8 = 0xfd;
const PARALLEL_LISTS: u8 = 0x7f;
const MARKED_ITEM: u8 = 0xfb;
/// The most list items, selectors of parallel lists, and field values that the
/// reader reads for each stored byte. An entity reference can open as a list of
/// any length.
const READS: usize = 16;
/// The entity that the node of a location names, and the nodes that it derives
/// from.
pub(in crate::legacy_entity) const NODE_ENTITY: &str = "_Creating_Spec";
pub(in crate::legacy_entity) const NODE_CHILDREN: &str = "_Idents";

/// Maximum nesting of the lists in one display value.
// resource-cap: MAX_DISPLAY_DEPTH = 2
const MAX_DISPLAY_DEPTH: usize = 16;

const PROTOTYPE_SLOT: u8 = 1;
const NUMBER_SLOT: u8 = 2;
const OWNER_SLOT: u8 = 4;
const MEMBER_SLOT: u8 = 8;

/// What an object record names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Reference<'a> {
    /// An entity of the run.
    Entity(u32),
    /// An entity of another document, by its stored identity.
    Document(&'a [u8]),
    /// An entity that the record states by a sixteen-byte universal identifier.
    Identifier(&'a [u8]),
}

/// One item of a field value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Item<'a> {
    pub(crate) reference: Reference<'a>,
    /// The field that the item selects of the entity.
    pub(crate) field: Option<&'a [u8]>,
}

/// The value of a field. A null item of a list is `None`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value<'a> {
    One(Item<'a>),
    List(Vec<Option<Item<'a>>>),
}

/// The object record of one entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ObjectRecord<'a> {
    /// The type of the entity. `None` where the record states no type.
    pub(crate) class: Option<Reference<'a>>,
    pub(crate) prototype: Option<Reference<'a>>,
    pub(crate) owner: Option<Reference<'a>>,
    /// The name and the value of each field.
    pub(crate) fields: Vec<(&'a [u8], Value<'a>)>,
}

impl<'a> ObjectRecord<'a> {
    /// The references of field `role`. `None` where the entity stores no such
    /// field.
    pub(crate) fn references(&self, role: &str) -> Option<Vec<Reference<'a>>> {
        let (_, value) = self
            .fields
            .iter()
            .find(|(name, _)| *name == role.as_bytes())?;
        Some(match value {
            Value::One(item) => vec![item.reference],
            Value::List(items) => items.iter().flatten().map(|item| item.reference).collect(),
        })
    }
}

/// One display property of an entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DisplayProperty<'a> {
    pub(crate) name: &'a [u8],
    /// The bytes of an inline value.
    pub(crate) inline: Option<&'a [u8]>,
}

/// What a run stores after its catalog opener.
#[derive(Debug, Default)]
pub(super) struct Stored<'a> {
    /// The object record of each entity after the first, up to the first one
    /// that is not read.
    pub(super) objects: Vec<ObjectRecord<'a>>,
    /// The display properties of each entity. Empty where they are not read.
    pub(super) display: Vec<Vec<DisplayProperty<'a>>>,
}

/// The type that each record of a run states before its catalog opener.
#[derive(Debug, Default)]
pub(super) struct StoredTypes<'a> {
    /// The type links, in the order of the records that store them.
    links: Vec<Reference<'a>>,
    /// The one-based place in `links` of each record's type, or zero for no
    /// type. `None` where the record's type token is not read.
    records: Vec<Option<u32>>,
}

impl<'a> StoredTypes<'a> {
    /// Take the type of the next record. `bytes` follow its entity identity.
    pub(super) fn push(&mut self, form: &StreamForm<'a>, table: &Table<'a>, bytes: &'a [u8]) {
        let stated = self.stated(form, table, bytes);
        self.records.push(stated);
    }

    /// `E5 <length:u32> <link>`, `FD <selector>`, or `81`.
    fn stated(&mut self, form: &StreamForm<'a>, table: &Table<'a>, bytes: &'a [u8]) -> Option<u32> {
        let at = form.type_token(bytes, |at| Some(table.name(bytes, at)?.1))?;
        match *bytes.get(at)? {
            LINK => {
                let (link, _) = framed(form.order, bytes, at)?;
                self.links.push(Reference::Document(link));
                u32::try_from(self.links.len()).ok()
            }
            WIDE_TYPE => Some(form.order.selector(bytes, at + 1)?.0),
            0x81 => Some(0),
            _ => None,
        }
    }
}

/// The bytes of `E5 <length:u32> <bytes>` at `at`, and their end.
pub(super) fn framed(order: ByteOrder, bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
    (bytes.get(at) == Some(&LINK)).then_some(())?;
    let start = at.checked_add(5)?;
    let length = usize::try_from(order.u32_at(bytes, at.checked_add(1)?)?).ok()?;
    let end = start.checked_add(length)?;
    Some((bytes.get(start..end)?, end))
}

/// What the run record of an entity states about its object record.
struct Expected<'a> {
    /// The names of the fields that the entity can store.
    roles: BTreeSet<&'a [u8]>,
    /// The place of the type. `None` where it is not read.
    class: Option<u32>,
    /// The run record has no name, so the object record is a node.
    unnamed: bool,
}

/// How a field value ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// Before a field that the run record of the entity has.
    AtStoredRole,
    /// Before any name.
    AtName,
}

/// The object record of each record of `run` after the first, in order, and the
/// display properties of `run`. The records end before the first one that does
/// not close or that states another type than its run record.
pub(super) fn read<'a>(
    data: &'a [u8],
    catalog_offset: usize,
    form: &StreamForm<'a>,
    table: &mut Table<'a>,
    types: StoredTypes<'a>,
    run: &[DesignRecord<'a>],
) -> Option<Stored<'a>> {
    let prefix = catalog_offset.checked_add(CATALOG_OPEN.len())?;
    let at = prefix.checked_add(SCHEMA_PROGRAM_PREFIX.len())?;
    if data.get(prefix..at)? != SCHEMA_PROGRAM_PREFIX {
        return None;
    }
    table.add(CATALOG_NAME);
    let entries = table.entries.len();
    let expected = run
        .iter()
        .zip(types.records)
        .skip(1)
        .map(|(record, class)| Expected {
            roles: record
                .fields
                .iter()
                .filter_map(|field| field.role.bytes())
                .collect(),
            class,
            unnamed: record.class.is_none() && record.value_name.is_none(),
        })
        .collect::<Vec<_>>();
    let mut read = |ends| {
        table.truncate(entries);
        let mut reader = Reader {
            bytes: data,
            at,
            form,
            table: &mut *table,
            ends,
            reads: WorkBudget::new(data.len().checked_sub(at)?.checked_mul(READS)?),
            links: types.links.len(),
            known: types.links.iter().copied().collect(),
            types: types.links.clone(),
        };
        let mut records = Vec::with_capacity(expected.len());
        for (index, record) in expected.iter().enumerate() {
            let Some(object) = reader.record(record, expected.get(index + 1)) else {
                break;
            };
            records.push(object);
        }
        let display = if records.len() == expected.len() {
            reader.display(run.len()).unwrap_or_default()
        } else {
            Vec::new()
        };
        Some(Stored {
            objects: records,
            display,
        })
    };
    let stored = read(Ends::AtStoredRole)?;
    if stored.objects.len() == expected.len() {
        return Some(stored);
    }
    let named = read(Ends::AtName)?;
    Some(if named.objects.len() == expected.len() {
        named
    } else {
        stored
    })
}

/// What a slot of a record names. `None` is a null or an absent slot.
struct Slot<'a>(Option<Reference<'a>>);

/// The bytes of a display value. `None` is a value that is not inline.
struct Inline<'a>(Option<&'a [u8]>);

struct Reader<'a, 'run> {
    bytes: &'a [u8],
    at: usize,
    form: &'run StreamForm<'a>,
    table: &'run mut Table<'a>,
    ends: Ends,
    /// The number of type links that the run records store.
    links: usize,
    /// The type links of the run records, then each other type at its first
    /// occurrence.
    types: Vec<Reference<'a>>,
    /// The members of `types`.
    known: HashSet<Reference<'a>>,
    /// The items and the field values that the reader can still read.
    reads: WorkBudget,
}

/// One reading of a field value, in the order in which the reader tries them.
#[derive(Clone, Copy)]
enum Form {
    /// A list whose second number is zero. `dimensions` tells whether a text
    /// of dimensions stands before the items.
    List {
        dimensions: bool,
    },
    Item,
    /// A list whose second number is not zero.
    OffsetList {
        dimensions: bool,
    },
}

const FORMS: [Form; 5] = [
    Form::List { dimensions: true },
    Form::List { dimensions: false },
    Form::Item,
    Form::OffsetList { dimensions: true },
    Form::OffsetList { dimensions: false },
];

/// A field whose value can have another reading.
struct Open {
    at: usize,
    entries: usize,
    /// The place in [`FORMS`] of the next reading.
    next: usize,
}

impl<'a> Reader<'a, '_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn take(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn selector(&mut self) -> Option<u32> {
        let (value, end) = self.form.order.selector(self.bytes, self.at)?;
        self.at = end;
        Some(value)
    }

    /// A text, which enters the string table at its first occurrence, or a
    /// reference to an entry.
    fn name(&mut self) -> Option<&'a [u8]> {
        let (name, end) = self.table.name(self.bytes, self.at)?;
        let text = name.bytes()?;
        self.table.add(text);
        self.at = end;
        Some(text)
    }

    fn framed(&mut self) -> Option<&'a [u8]> {
        let (bytes, end) = framed(self.form.order, self.bytes, self.at)?;
        self.at = end;
        Some(bytes)
    }

    fn record(
        &mut self,
        expected: &Expected<'a>,
        next: Option<&Expected<'a>>,
    ) -> Option<ObjectRecord<'a>> {
        if expected.unnamed && self.peek() == Some(NULL) {
            return self.node();
        }
        let lead = self.peek()?;
        self.at += 1;
        let bits = self.form.object_slot_bits();
        let slots = lead & ((1 << bits) - 1);
        let Slot(class) = self.class(u32::from(lead >> bits), expected.class)?;
        let Slot(prototype) = self.slot(slots & PROTOTYPE_SLOT != 0)?;
        if slots & MEMBER_SLOT != 0 {
            if !self.take(NULL) {
                self.name()?;
            }
            self.selector()?;
        }
        if slots & NUMBER_SLOT != 0 {
            self.selector()?;
        }
        let Slot(owner) = self.slot(slots & OWNER_SLOT != 0)?;
        self.slot(true)?;
        Some(ObjectRecord {
            class,
            prototype,
            owner,
            fields: self.fields(expected, next)?,
        })
    }

    /// `FE <owner> 82 <count> <entity>{count} 82 <count> <child>{count}`.
    fn node(&mut self) -> Option<ObjectRecord<'a>> {
        self.at += 1;
        let Slot(owner) = self.slot(true)?;
        let fields = [NODE_ENTITY, NODE_CHILDREN]
            .into_iter()
            .map(|name| {
                (self.selector()? == 1).then_some(())?;
                let count = self.selector()?;
                let mut items = Vec::new();
                for _ in 0..count {
                    self.nullable_item(&mut items)?;
                }
                Some((name.as_bytes(), Value::List(items)))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(ObjectRecord {
            class: None,
            prototype: None,
            owner,
            fields,
        })
    }

    /// The type of a record whose first byte states `index`.
    fn class(&mut self, index: u32, stated: Option<u32>) -> Option<Slot<'a>> {
        let index = if index != 0 {
            index
        } else if self.take(WIDE_TYPE) {
            self.selector()?
        } else {
            let named = self.take(NULL);
            let class = if named && self.take(NULL) {
                None
            } else {
                Some(self.reference()?)
            };
            if named {
                self.name()?;
            }
            if let Some(class) = class {
                if self.known.insert(class) {
                    self.types.push(class);
                }
                return Some(Slot(Some(class)));
            }
            0
        };
        let place = usize::try_from(index).ok()?;
        let agrees =
            stated.is_none_or(|stated| stated == index || (stated == 0 && place > self.links));
        if !agrees {
            return None;
        }
        match place.checked_sub(1) {
            Some(place) => Some(Slot(Some(*self.types.get(place)?))),
            None => Some(Slot(None)),
        }
    }

    /// A slot that can be null.
    fn slot(&mut self, present: bool) -> Option<Slot<'a>> {
        if !present || self.take(NULL) {
            return Some(Slot(None));
        }
        Some(Slot(Some(self.reference()?)))
    }

    /// `05? (E5 <link> | F6 <byte[16]>)? <selector>`, `07 <selector> E5 <link>`,
    /// or `09 (E5 <link>)? <selector> <name>`.
    fn reference(&mut self) -> Option<Reference<'a>> {
        let form = self
            .peek()
            .filter(|form| matches!(form, 0x05 | 0x07 | 0x09));
        self.at += usize::from(form.is_some());
        let mut stored = match self.peek()? {
            LINK => Some(Reference::Document(self.framed()?)),
            0xf6 => {
                let start = self.at.checked_add(1)?;
                let end = start.checked_add(16)?;
                let bytes = self.bytes.get(start..end)?;
                self.at = end;
                Some(Reference::Identifier(bytes))
            }
            _ => None,
        };
        let entity = self.selector()?;
        match form {
            Some(0x07) => stored = Some(Reference::Document(self.framed()?)),
            Some(0x09) => {
                self.name()?;
            }
            _ => {}
        }
        Some(stored.unwrap_or(Reference::Entity(entity)))
    }

    /// Add `FE` or an item to `items`.
    fn nullable_item(&mut self, items: &mut Vec<Option<Item<'a>>>) -> Option<()> {
        self.reads.charge().then_some(())?;
        let item = if self.take(NULL) {
            None
        } else {
            Some(self.item()?)
        };
        items.push(item);
        Some(())
    }

    /// `FD <reference> <name>`, a field of another entity, or a reference.
    fn item(&mut self) -> Option<Item<'a>> {
        let member = self.take(MEMBER);
        let reference = self.reference()?;
        let field = if member { Some(self.name()?) } else { None };
        Some(Item { reference, field })
    }

    /// `(<role> <value>)* FE`. A value has no length and its readings overlap,
    /// so the record has the first readings with which it closes.
    fn fields(
        &mut self,
        expected: &Expected<'a>,
        next: Option<&Expected<'a>>,
    ) -> Option<Vec<(&'a [u8], Value<'a>)>> {
        let mut fields = Vec::<(&'a [u8], Value<'a>)>::new();
        let mut stored = HashSet::new();
        let mut open = Vec::<Open>::new();
        loop {
            let closed = self.take(NULL);
            if closed && self.record_follows(next) {
                return Some(fields);
            }
            if !closed {
                open.push(Open {
                    at: self.at,
                    entries: self.table.entries.len(),
                    next: 0,
                });
            }
            loop {
                let field = open.last_mut()?;
                let form = FORMS.get(field.next).copied();
                field.next += 1;
                self.at = field.at;
                self.table.truncate(field.entries);
                for (role, _) in fields.drain(open.len() - 1..) {
                    stored.remove(role);
                }
                self.reads.charge().then_some(())?;
                let Some(form) = form else {
                    open.pop();
                    continue;
                };
                if let Some(field) = self.field(form, expected, &stored) {
                    stored.insert(field.0);
                    fields.push(field);
                    break;
                }
            }
        }
    }

    /// Whether the bytes after a record can open the record `next`.
    fn record_follows(&self, next: Option<&Expected<'a>>) -> bool {
        let Some(next) = next else {
            return true;
        };
        let Some(lead) = self.peek() else {
            return false;
        };
        let class = u32::from(lead >> self.form.object_slot_bits());
        if next.unnamed && lead == NULL {
            return true;
        }
        class == 0
            || next
                .class
                .is_none_or(|stated| stated == class || stated == 0)
    }

    /// The field at the place of the reader, whose value has the reading
    /// `form`. `stored` has the roles of the fields before it.
    fn field(
        &mut self,
        form: Form,
        expected: &Expected<'a>,
        stored: &HashSet<&'a [u8]>,
    ) -> Option<(&'a [u8], Value<'a>)> {
        let role = self.name()?;
        if self.ends == Ends::AtStoredRole {
            (!stored.contains(role) && expected.roles.contains(role)).then_some(())?;
        }
        let value = if self.take(PARALLEL_LISTS) {
            matches!(form, Form::Item).then_some(())?;
            self.parallel_lists()?;
            Value::List(Vec::new())
        } else {
            match form {
                Form::List { dimensions } => self.list(true, dimensions)?,
                Form::OffsetList { dimensions } => self.list(false, dimensions)?,
                Form::Item => Value::One(self.item()?),
            }
        };
        self.at_end_of_value(expected).then_some((role, value))
    }

    fn at_end_of_value(&self, expected: &Expected<'a>) -> bool {
        self.peek() == Some(NULL)
            || self
                .table
                .name(self.bytes, self.at)
                .and_then(|(name, _)| name.bytes())
                .is_some_and(|name| match self.ends {
                    Ends::AtStoredRole => expected.roles.contains(name),
                    Ends::AtName => true,
                })
    }

    /// `<selector> <count> <selector>{count} <count> <selector>{count}`.
    fn parallel_lists(&mut self) -> Option<()> {
        self.selector()?;
        let count = self.selector()?;
        self.selectors(count)?;
        (self.selector()? == count).then_some(())?;
        self.selectors(count)
    }

    fn selectors(&mut self, count: u32) -> Option<()> {
        for _ in 0..count {
            self.reads.charge().then_some(())?;
            self.selector()?;
        }
        Some(())
    }

    /// `<count> <offset> <dimensions>? (FB? <item>){count}`.
    fn list(&mut self, starts_at_zero: bool, dimensions: bool) -> Option<Value<'a>> {
        let count = self.selector()?;
        ((self.selector()? == 0) == starts_at_zero).then_some(())?;
        let dimensioned = count != 0 && self.at_dimensions();
        if dimensioned && dimensions {
            self.name()?;
        } else if !dimensioned && !dimensions {
            return None;
        }
        let mut items = Vec::new();
        for _ in 0..count {
            self.take(MARKED_ITEM);
            self.nullable_item(&mut items)?;
            if self.form.list_items_store_identities() {
                self.selector()?;
            }
        }
        Some(Value::List(items))
    }

    /// `<count> (<name> <value>){count}` for each entity, and then `81? FE`.
    fn display(&mut self, entities: usize) -> Option<Vec<Vec<DisplayProperty<'a>>>> {
        let mut groups = Vec::new();
        for _ in 0..entities {
            let count = self.selector()?;
            let mut group = Vec::new();
            for _ in 0..count {
                self.reads.charge().then_some(())?;
                let name = self.name()?;
                let Inline(inline) = self.display_value(0)?;
                group.push(DisplayProperty { name, inline });
            }
            groups.push(group);
        }
        self.take(0x81);
        self.take(NULL).then_some(groups)
    }

    fn display_value(&mut self, depth: usize) -> Option<Inline<'a>> {
        let kind = self.peek()?;
        self.at += 1;
        match kind {
            0x81 | 0x8f => {}
            0x83..=0x86 => {
                self.selector()?;
            }
            0x87 => {
                self.at += match self.peek()? {
                    0xe6 => 9,
                    0xe7..=0xe9 => 1,
                    _ => return None,
                };
            }
            0x8c => {
                self.name()?;
            }
            0x8d if depth < MAX_DISPLAY_DEPTH => {
                for _ in 0..self.selector()? {
                    self.reads.charge().then_some(())?;
                    self.display_value(depth + 1)?;
                }
            }
            0x8e => match self.peek()? {
                LINK => {
                    self.framed()?;
                }
                code @ 0xe8..=0xef => {
                    let start = self.at.checked_add(2)?;
                    let end = start.checked_add(usize::from(code - 0xe7))?;
                    self.at = end;
                    return Some(Inline(Some(self.bytes.get(start..end)?)));
                }
                _ => return None,
            },
            LINK => {
                self.at -= 1;
                self.framed()?;
            }
            _ => return None,
        }
        Some(Inline(None))
    }

    /// Whether the next name is `<digit>` or `(<digit> "_")+`.
    fn at_dimensions(&self) -> bool {
        self.table
            .name(self.bytes, self.at)
            .and_then(|(name, _)| name.bytes())
            .is_some_and(|text| match text {
                [digit] => digit.is_ascii_digit(),
                [] => false,
                pairs => pairs
                    .chunks(2)
                    .all(|pair| matches!(pair, [digit, b'_'] if digit.is_ascii_digit())),
            })
    }
}

#[cfg(test)]
mod tests;
