// SPDX-License-Identifier: Apache-2.0
//! The property table of a value payload (`catia.md` §7.3.3).

use cadmpeg_core::decode::View;

use super::entity_record::CatiaEntityRecord;
use super::feature_tree::field_at;
use super::{CatiaCatalog, CatiaCatalogEntry};
use crate::wire::bytes::f64_le;
use crate::wire::tokens::entity_identity;

const NULL: u8 = 0xfe;
/// The token before the items of a list.
const ITEMS: u8 = 0x81;
/// The bit of a flags byte that marks a counted list.
const LIST: u8 = 0x20;
/// The bit of a layout byte that marks a state after the value.
const STATE: u8 = 0x01;
/// The opening of the state after a value.
const STATE_OPENING: [u8; 5] = [0x88, 0x81, 0x81, 0x81, 0x81];
/// The body of an entity token without a stored identity.
const LOCAL_IDENTITY: [u8; 3] = [0xe8, 0x01, 0x6f];

/// The kinds of a property value and of a suffix value.
pub(super) mod kind {
    pub(crate) const REAL: u8 = 0x07;
    pub(crate) const OCTETS: u8 = 0x0a;
    pub(crate) const ENUMERATION: u8 = 0x11;
    pub(crate) const TEXT: u8 = 0x12;
    pub(crate) const QUANTITY: u8 = 0x15;
    pub(crate) const IDENTITY: u8 = 0x18;
    pub(crate) const INTEGER: u8 = 0x1c;
    pub(crate) const PACKED_TEXT: u8 = 0x1d;
}

/// One item of a property value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Item<'a> {
    Null,
    /// One identity token. The kind of the property gives its meaning.
    Integer(i32),
    Real(f64),
    Text(Text<'a>),
    /// The stored identity of an entity. `None` where the item has the local
    /// form.
    Identity(Option<&'a [u8]>),
}

/// A field token in the place of a value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Text<'a> {
    /// Offset of the token in the payload.
    pub(crate) offset: usize,
    pub(crate) entry: &'a CatiaCatalogEntry,
}

#[derive(Debug, PartialEq)]
pub(crate) enum PropertyValue<'a> {
    Octets(&'a [u8]),
    One(Item<'a>),
    List(Vec<Item<'a>>),
}

/// The properties of one value payload.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Properties<'a> {
    /// The properties before the first byte that belongs to none.
    table: Vec<(&'a str, PropertyValue<'a>)>,
    /// A byte of the payload belongs to no property.
    truncated: bool,
}

impl<'a> Properties<'a> {
    pub(crate) fn read(entity: &'a CatiaEntityRecord, catalog: &'a CatiaCatalog) -> Self {
        Self::of(entity.value_payload(), catalog)
    }

    /// The table `FE* (<name> <identity> <type> <value> [<state>] <slot>)* FE*`.
    pub(crate) fn of(payload: &'a [u8], catalog: &'a CatiaCatalog) -> Self {
        let mut reader = Reader {
            payload,
            catalog,
            at: 0,
        };
        let mut table = Vec::new();
        let mut truncated = false;
        while reader.skip_nulls() {
            let Some(property) = reader.property() else {
                truncated = true;
                break;
            };
            table.push(property);
        }
        Self { table, truncated }
    }

    /// Whether the payload states that it has no property `name`.
    pub(crate) fn lacks(&self, name: &str) -> bool {
        !self.truncated && self.table.iter().all(|(property, _)| *property != name)
    }

    /// Whether the payload states that it has no value of property `name`.
    pub(crate) fn is_unset(&self, name: &str) -> bool {
        self.lacks(name) || self.one(name) == Some(&PropertyValue::One(Item::Null))
    }

    /// Whether property `name` is an empty list.
    pub(crate) fn has_empty_list(&self, name: &str) -> bool {
        matches!(self.one(name), Some(PropertyValue::List(items)) if items.is_empty())
    }

    /// Whether the payload has one property `name`.
    pub(crate) fn states(&self, name: &str) -> bool {
        self.one(name).is_some()
    }

    /// The value of the one property `name`.
    fn one(&self, name: &str) -> Option<&PropertyValue<'a>> {
        let mut values = self.table.iter().filter(|(property, _)| *property == name);
        let (_, value) = values.next()?;
        values.next().is_none().then_some(value)
    }

    /// The items of the one property `name`.
    fn items(&self, name: &str) -> &[Item<'a>] {
        match self.one(name) {
            Some(PropertyValue::One(item)) => std::slice::from_ref(item),
            Some(PropertyValue::List(items)) => items,
            Some(PropertyValue::Octets(_)) | None => &[],
        }
    }

    pub(crate) fn integer(&self, name: &str) -> Option<i32> {
        match self.one(name)? {
            PropertyValue::One(Item::Integer(value)) => Some(*value),
            _ => None,
        }
    }

    /// The one integer, or the counted integers, of property `name`.
    pub(crate) fn integers(&self, name: &str) -> Option<Vec<i32>> {
        let integers = self
            .items(name)
            .iter()
            .map(|item| match item {
                Item::Integer(value) => Some(*value),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        (!integers.is_empty()).then_some(integers)
    }

    /// The one real, or the counted reals, of property `name`.
    pub(crate) fn reals(&self, name: &str) -> Option<Vec<f64>> {
        let reals = self
            .items(name)
            .iter()
            .map(|item| match item {
                Item::Real(value) => Some(*value),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        (!reals.is_empty()).then_some(reals)
    }

    pub(crate) fn text(&self, name: &str) -> Option<Text<'a>> {
        match self.one(name)? {
            PropertyValue::One(Item::Text(text)) => Some(*text),
            _ => None,
        }
    }

    /// The one text, or the counted texts, of property `name`. A null item is
    /// an empty text.
    pub(crate) fn texts(&self, name: &str) -> Option<Vec<&'a str>> {
        let texts = self
            .items(name)
            .iter()
            .map(|item| match item {
                Item::Text(text) => Some(text.entry.value.as_str()),
                Item::Null => Some(""),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        (!texts.is_empty()).then_some(texts)
    }

    pub(crate) fn octets(&self, name: &str) -> &'a [u8] {
        match self.one(name) {
            Some(PropertyValue::Octets(bytes)) => bytes,
            _ => &[],
        }
    }

    /// The stored identities among the items of property `name`.
    pub(crate) fn identities<'s>(&'s self, name: &str) -> impl Iterator<Item = &'a [u8]> + 's {
        self.items(name).iter().filter_map(|item| match item {
            Item::Identity(identity) => *identity,
            _ => None,
        })
    }
}

struct Reader<'a> {
    payload: &'a [u8],
    catalog: &'a CatiaCatalog,
    at: usize,
}

impl<'a> Reader<'a> {
    /// Step over a run of `FE`. Whether a byte is left.
    fn skip_nulls(&mut self) -> bool {
        while self.payload.get(self.at) == Some(&NULL) {
            self.at += 1;
        }
        self.at < self.payload.len()
    }

    fn byte(&mut self) -> Option<u8> {
        let byte = *self.payload.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(length)?;
        let bytes = self.payload.get(self.at..end)?;
        self.at = end;
        Some(bytes)
    }

    /// Whether `bytes` are next. They are stepped over.
    fn take_if(&mut self, bytes: &[u8]) -> bool {
        let next = self.payload.get(self.at..).unwrap_or_default();
        let found = next.starts_with(bytes);
        if found {
            self.at += bytes.len();
        }
        found
    }

    fn identity(&mut self) -> Option<u32> {
        let (identity, end) = entity_identity(self.payload, self.at)?;
        self.at = end;
        Some(identity)
    }

    fn entry(&mut self) -> Option<&'a CatiaCatalogEntry> {
        let (entry, end) = field_at(self.payload, self.at, self.catalog)?;
        self.at = end;
        Some(entry)
    }

    fn property(&mut self) -> Option<(&'a str, PropertyValue<'a>)> {
        let name = &self.entry()?.value;
        self.identity()?;
        let layout = match self.byte()? {
            0xe8 => false,
            0xe9 => true,
            _ => return None,
        };
        let (flags, kind) = (self.byte()?, self.byte()?);
        let layout = if layout { self.byte()? } else { 0 };
        self.entry()?;
        let value = self.value(flags, kind)?;
        if layout & STATE != 0 {
            self.state()?;
        }
        if !self.take_if(&[NULL]) {
            self.entry()?;
        }
        Some((name, value))
    }

    fn value(&mut self, flags: u8, kind: u8) -> Option<PropertyValue<'a>> {
        if flags & LIST == 0 || self.payload.get(self.at) == Some(&NULL) {
            return self.item(kind).map(PropertyValue::One);
        }
        let count = self.identity()?;
        if !self.take_if(&[ITEMS]) && count > 0 {
            return None;
        }
        if kind == kind::OCTETS {
            return self
                .take(usize::try_from(count).ok()?)
                .map(PropertyValue::Octets);
        }
        let mut items = Vec::new();
        for _ in 0..count {
            items.push(self.item(kind)?);
            if kind == kind::IDENTITY {
                self.identity()?;
            }
        }
        Some(PropertyValue::List(items))
    }

    fn item(&mut self, kind: u8) -> Option<Item<'a>> {
        if self.take_if(&[NULL]) {
            return Some(Item::Null);
        }
        Some(match kind {
            kind::REAL => Item::Real(self.real()?),
            kind::TEXT | kind::PACKED_TEXT => Item::Text(Text {
                offset: self.at,
                entry: self.entry()?,
            }),
            kind::IDENTITY => {
                self.identity()?;
                Item::Identity(if self.take_if(&LOCAL_IDENTITY) {
                    None
                } else {
                    self.take_if(&[0xe5]).then_some(())?;
                    let length = View::u32_le_at(self.payload, self.at)?;
                    self.at += 4;
                    Some(self.take(usize::try_from(length).ok()?)?)
                })
            }
            _ => Item::Integer(self.identity()?.cast_signed()),
        })
    }

    fn real(&mut self) -> Option<f64> {
        let (value, end) = real(self.payload, self.at)?;
        self.at = end;
        Some(value)
    }

    /// `<opening> <link> <count> <real>{count} <link>`.
    fn state(&mut self) -> Option<()> {
        self.take_if(&STATE_OPENING).then_some(())?;
        self.link()?;
        for _ in 0..self.identity()? {
            self.real()?;
        }
        self.link()
    }

    /// Zero, or a negative count and that many field tokens.
    fn link(&mut self) -> Option<()> {
        let count = self.identity()?.cast_signed();
        (count <= 0).then_some(())?;
        for _ in 0..count.unsigned_abs() {
            self.entry()?;
        }
        Some(())
    }
}

/// The finite real of the token at `at` and the offset after it.
pub(super) fn real(bytes: &[u8], at: usize) -> Option<(f64, usize)> {
    match bytes.get(at)? {
        0xe6 => Some((f64_le(bytes, at + 1)?.get(), at + 9)),
        0xe7 => Some((1.0, at + 1)),
        0xe8 => Some((0.0, at + 1)),
        0xe9 => Some((-1.0, at + 1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
