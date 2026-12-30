// SPDX-License-Identifier: Apache-2.0
//! Object records of a legacy run (`docs/formats/catia.md` §7.1): the type, the
//! prototype, the owner, and the references of each entity, after the catalog
//! opener that closes the run, and then the display properties of each entity.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashSet};

use cadmpeg_core::decode::WorkBudget;

use super::super::stream_form::StreamForm;
use super::super::{CATALOG_OPEN, SCHEMA_PROGRAM_PREFIX};
use super::{DesignRecord, Table};
use crate::wire::tokens::ByteOrder;

const CATALOG_NAME: &[u8] = b"CATCatalogManager";

const NULL: u8 = 0xfe;
const LINK: u8 = 0xe5;
const WIDE_TYPE: u8 = 0xfd;
const MEMBER: u8 = 0xfd;
const PARALLEL_LISTS: u8 = 0x7f;
const MARKED_ITEM: u8 = 0xfb;
const READS: usize = 16;
pub(in crate::legacy_entity) const NODE_ENTITY: &str = "_Creating_Spec";
pub(in crate::legacy_entity) const NODE_CHILDREN: &str = "_Idents";

const PROTOTYPE_SLOT: u8 = 1;
const NUMBER_SLOT: u8 = 2;
const OWNER_SLOT: u8 = 4;
const MEMBER_SLOT: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Reference<'a> {
    Entity(u32),
    Document(&'a [u8]),
    Identifier(&'a [u8]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Item<'a> {
    pub(crate) reference: Reference<'a>,
    pub(crate) field: Option<&'a [u8]>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value<'a> {
    One(Item<'a>),
    List(Vec<Option<Item<'a>>>),
    ParallelLists,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ObjectRecord<'a> {
    pub(crate) class: Option<Reference<'a>>,
    pub(crate) prototype: Option<Reference<'a>>,
    pub(crate) owner: Option<Reference<'a>>,
    pub(crate) fields: Vec<(&'a [u8], Value<'a>)>,
}

impl<'a> ObjectRecord<'a> {
    pub(crate) fn references(&self, role: &str) -> Option<Vec<Reference<'a>>> {
        let (_, value) = self
            .fields
            .iter()
            .find(|(name, _)| *name == role.as_bytes())?;
        match value {
            Value::One(item) => Some(vec![item.reference]),
            Value::List(items) => Some(items.iter().flatten().map(|item| item.reference).collect()),
            Value::ParallelLists => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DisplayProperty<'a> {
    pub(crate) name: &'a [u8],
    pub(crate) inline: Option<&'a [u8]>,
}

#[derive(Debug, Default)]
pub(super) struct Stored<'a> {
    pub(super) objects: Vec<ObjectRecord<'a>>,
    pub(super) display: Vec<Vec<DisplayProperty<'a>>>,
}

#[derive(Debug, Default)]
pub(super) struct StoredTypes<'a> {
    links: Vec<Reference<'a>>,
    records: Vec<Option<u32>>,
}

impl<'a> StoredTypes<'a> {
    pub(super) fn push(&mut self, form: &StreamForm<'a>, table: &Table<'a>, bytes: &'a [u8]) {
        let stated = self.stated(form, table, bytes);
        self.records.push(stated);
    }

    fn stated(&mut self, form: &StreamForm<'a>, table: &Table<'a>, bytes: &'a [u8]) -> Option<u32> {
        let at = form.type_token(bytes, |at| Some(table.name(bytes, at)?.1))?;
        match *bytes.get(at)? {
            LINK => {
                let (link, _) = framed(form.order, bytes, at)?;
                self.links.push(Reference::Document(link));
                u32::try_from(self.links.len()).ok()
            }
            WIDE_TYPE => Some(form.order.selector(bytes, at.checked_add(1)?)?.0),
            0x81 => Some(0),
            _ => None,
        }
    }
}

pub(super) fn framed(order: ByteOrder, bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
    (bytes.get(at) == Some(&LINK)).then_some(())?;
    let start = at.checked_add(5)?;
    let length = usize::try_from(order.u32_at(bytes, at.checked_add(1)?)?).ok()?;
    let end = start.checked_add(length)?;
    Some((bytes.get(start..end)?, end))
}

struct Expected<'a> {
    roles: BTreeSet<&'a [u8]>,
    class: Option<u32>,
    unnamed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    AtStoredRole,
    AtName,
}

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
            let next = index.checked_add(1).and_then(|next| expected.get(next));
            let Some(object) = reader.record(record, next) else {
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

struct Slot<'a>(Option<Reference<'a>>);

struct Inline<'a>(Option<&'a [u8]>);

struct Reader<'a, 'run> {
    bytes: &'a [u8],
    at: usize,
    form: &'run StreamForm<'a>,
    table: &'run mut Table<'a>,
    ends: Ends,
    links: usize,
    types: Vec<Reference<'a>>,
    known: HashSet<Reference<'a>>,
    reads: WorkBudget,
}

#[derive(Clone, Copy)]
enum Form {
    List { dimensions: bool },
    Item,
    OffsetList { dimensions: bool },
}

const FORMS: [Form; 5] = [
    Form::List { dimensions: true },
    Form::List { dimensions: false },
    Form::Item,
    Form::OffsetList { dimensions: true },
    Form::OffsetList { dimensions: false },
];

struct Open {
    at: usize,
    entries: usize,
    next: usize,
}

impl<'a> Reader<'a, '_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.peek() != Some(byte) {
            return false;
        }
        let Some(next) = self.at.checked_add(1) else {
            return false;
        };
        self.at = next;
        true
    }

    fn selector(&mut self) -> Option<u32> {
        let (value, end) = self.form.order.selector(self.bytes, self.at)?;
        self.at = end;
        Some(value)
    }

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
        self.at = self.at.checked_add(1)?;
        let bits = self.form.object_slot_bits();
        let slots = lead & 1_u8.checked_shl(bits)?.checked_sub(1)?;
        let Slot(class) = self.class(u32::from(lead.checked_shr(bits)?), expected.class)?;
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

    fn node(&mut self) -> Option<ObjectRecord<'a>> {
        self.at = self.at.checked_add(1)?;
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

    fn slot(&mut self, present: bool) -> Option<Slot<'a>> {
        if !present || self.take(NULL) {
            return Some(Slot(None));
        }
        Some(Slot(Some(self.reference()?)))
    }

    fn reference(&mut self) -> Option<Reference<'a>> {
        let form = self
            .peek()
            .filter(|form| matches!(form, 0x05 | 0x07 | 0x09));
        self.at = self.at.checked_add(usize::from(form.is_some()))?;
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

    fn item(&mut self) -> Option<Item<'a>> {
        let member = self.take(MEMBER);
        let reference = self.reference()?;
        let field = if member { Some(self.name()?) } else { None };
        Some(Item { reference, field })
    }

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
                field.next = field.next.checked_add(1)?;
                self.at = field.at;
                self.table.truncate(field.entries);
                let keep = open.len().checked_sub(1)?;
                for (role, _) in fields.drain(keep..) {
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

    fn record_follows(&self, next: Option<&Expected<'a>>) -> bool {
        let Some(next) = next else {
            return true;
        };
        let Some(lead) = self.peek() else {
            return false;
        };
        let Some(class) = lead
            .checked_shr(self.form.object_slot_bits())
            .map(u32::from)
        else {
            return false;
        };
        if next.unnamed && lead == NULL {
            return true;
        }
        class == 0
            || next
                .class
                .is_none_or(|stated| stated == class || stated == 0)
    }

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
            Value::ParallelLists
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
        match crate::value_block::walk_display_value(self, depth)? {
            crate::value_block::DisplayWalk::Value => Some(Inline(None)),
            crate::value_block::DisplayWalk::Inline(slice) => Some(Inline(Some(slice))),
        }
    }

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

impl<'a> crate::value_block::DisplayValueCursor<'a> for Reader<'a, '_> {
    fn bytes(&self) -> &'a [u8] {
        self.bytes
    }
    fn at(&mut self) -> &mut usize {
        &mut self.at
    }
    fn read_selector(&mut self) -> Option<u32> {
        self.selector()
    }
    fn read_name(&mut self) -> Option<()> {
        self.name()?;
        Some(())
    }
    fn read_tag_8f(&mut self) -> Option<()> {
        Some(())
    }
    fn read_u32(&self, at: usize) -> Option<u32> {
        self.form.order.u32_at(self.bytes, at)
    }
    fn charge(&mut self) -> bool {
        self.reads.charge()
    }
}

#[cfg(test)]
mod tests;
