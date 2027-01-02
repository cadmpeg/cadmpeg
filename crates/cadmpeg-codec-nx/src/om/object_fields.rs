// SPDX-License-Identifier: Apache-2.0
//! The objects of an object-model section, field by field
//! (`siemens_nx.md` §3.4 and §7.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use super::field_forms::{read_link, read_list, read_string, FieldString, Link, NO_OBJECT};
use super::model_objects::{read_om_scalar, read_saves, ModelObjectTable};
use super::number_token::{read_index, read_number, read_short};
use super::section_frame::FramedSection;
use super::TypeDefinition;

const DEFAULT_ROW_CLASS: &str = "UGS::RM_creation_display_data";
const NAME_CLASS: &str = "UGS::NAMREC";
const NAME_AREA: i64 = 0x7_0166;
/// The state of an object that the part has now.
const PRESENT: i64 = 3;

/// The reader of a section that gives the bytes of its objects.
#[derive(Clone, Copy)]
pub(super) enum Objects<'a> {
    Model(&'a ModelObjectTable<'a>),
    Framed(&'a FramedSection<'a>),
}

impl<'a> Objects<'a> {
    pub(super) fn object(self, index: usize) -> Option<(&'a [u8], u64)> {
        match self {
            Self::Model(table) => table.object(index),
            Self::Framed(section) => section.object(index),
        }
    }
}

/// The objects of one section, and the classes that it declares.
pub(super) struct Section<'a> {
    pub(super) objects: Objects<'a>,
    pub(super) classes: &'a [TypeDefinition<'a>],
}

/// The fields that every object with a type number starts with.
pub(super) struct Head {
    pub(super) name: Option<String>,
    /// The links of each area, by the number of the area.
    links: Vec<(i64, Vec<Link>)>,
    pub(super) kind: i64,
    pub(super) subtype: i64,
    pub(super) state: i64,
}

impl Head {
    /// The links of the area `id`, or none where the object has no such area.
    pub(super) fn area(&self, id: i64) -> &[Link] {
        self.links
            .iter()
            .find_map(|(area, links)| (*area == id).then_some(links.as_slice()))
            .unwrap_or_default()
    }
}

impl<'a> Section<'a> {
    pub(super) fn record(&self, index: usize) -> Option<Fields<'a>> {
        let (bytes, source_offset) = self.objects.object(index)?;
        Some(Fields {
            bytes,
            source_offset,
            at: 0,
            own: index,
            classes: self.classes,
        })
    }

    /// The main object of the section, which its first link names.
    pub(super) fn main_record(&self) -> Option<Fields<'a>> {
        self.record(target(self.record(0)?.link()?)?)
    }

    /// The first object of each type, from the part record.
    pub(super) fn chain_heads(&self) -> Option<Vec<(i64, usize)>> {
        let mut fields = self.main_record()?;
        fields.read(read_saves)?;
        let heads = fields.list(Fields::link)?;
        fields.list(|row| {
            (row.class()? == DEFAULT_ROW_CLASS).then_some(())?;
            for _ in 0..3 {
                row.read(read_number)?;
            }
            for _ in 0..2 {
                row.read(read_short)?;
            }
            row.byte()
        })?;
        for _ in 0..3 {
            fields.link()?;
        }
        let types = fields.list(|types| types.read(read_number))?;
        (types.len() == heads.len()).then_some(())?;
        types
            .into_iter()
            .zip(heads)
            .map(|(kind, head)| Some((kind, target(head)?)))
            .collect()
    }

    /// The objects of one type, each of which links to the next, and whether
    /// the last of them ends the chain.
    pub(super) fn chain(&self, heads: &[(i64, usize)], kind: i64) -> (Vec<usize>, bool) {
        let mut records = Vec::new();
        let mut seen = BTreeSet::new();
        let mut next = heads
            .iter()
            .find_map(|&(listed, head)| (listed == kind).then_some(head));
        while let Some(index) = next {
            if !seen.insert(index) {
                return (records, false);
            }
            records.push(index);
            let link = self.record(index).and_then(|mut fields| {
                fields.read(read_saves)?;
                fields.link()
            });
            next = match link {
                Some(Link::Record(index)) => Some(index),
                Some(Link::Null) => None,
                Some(Link::Row(_)) | None => return (records, false),
            };
        }
        (records, true)
    }

    /// Whether the object is one of the type `kind` that the part does not have
    /// now.
    pub(super) fn is_absent(&self, index: usize, kind: i64) -> bool {
        self.record(index)
            .and_then(|mut fields| fields.head())
            .is_some_and(|head| head.kind == kind && head.state != PRESENT)
    }
}

/// The object of the section that `link` names.
pub(super) fn target(link: Link) -> Option<usize> {
    match link {
        Link::Record(index) => Some(index),
        Link::Null | Link::Row(_) => None,
    }
}

/// The fields of one object, from its first byte.
#[derive(Clone)]
pub(super) struct Fields<'a> {
    bytes: &'a [u8],
    pub(super) source_offset: u64,
    at: usize,
    own: usize,
    classes: &'a [TypeDefinition<'a>],
}

impl<'a> Fields<'a> {
    pub(super) fn read<T>(
        &mut self,
        read: impl FnOnce(&'a [u8], &mut usize) -> Option<T>,
    ) -> Option<T> {
        read(self.bytes, &mut self.at)
    }

    pub(super) fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at = self.at.checked_add(1)?;
        Some(byte)
    }

    pub(super) fn link(&mut self) -> Option<Link> {
        let own = self.own;
        self.read(|bytes, at| read_link(bytes, at, own))
    }

    /// Whether a field for a held object holds one. Passes the byte for none.
    pub(super) fn holds_object(&mut self) -> Option<bool> {
        if *self.bytes.get(self.at)? != NO_OBJECT {
            return Some(true);
        }
        self.byte()?;
        Some(false)
    }

    /// The class of a held object.
    pub(super) fn class(&mut self) -> Option<&'a str> {
        let ordinal = self.read(read_index)?;
        Some(self.classes.get(ordinal)?.name)
    }

    pub(super) fn scalars<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut values = [0.0; N];
        for value in &mut values {
            *value = self.read(read_om_scalar)?;
        }
        Some(values)
    }

    pub(super) fn list<T>(
        &mut self,
        mut item: impl FnMut(&mut Self) -> Option<T>,
    ) -> Option<Vec<T>> {
        let mut items = Vec::new();
        for _ in 0..self.read(read_list)? {
            items.push(item(self)?);
        }
        Some(items)
    }

    pub(super) fn head(&mut self) -> Option<Head> {
        self.read(read_saves)?;
        self.link()?;
        let mut name = None;
        let mut links = Vec::new();
        // The classes of a chain stand before the fields of its last object.
        for option in self.chain_classes()?.into_iter().rev() {
            (option == "UGS::OM::OptPointerValue").then_some(())?;
            matches!(self.link()?, Link::Row(_)).then_some(())?;
            for area in self.chain_classes()?.into_iter().rev() {
                let id = self.read(read_number)?;
                match area {
                    "UGS::RM_one_link_record_area" => {
                        links.push((id, vec![self.link()?]));
                    }
                    "UGS::RM_link_record_area" => {
                        links.push((id, self.list(Self::link)?));
                    }
                    "UGS::RM_one_complex_record_area" => {
                        (self.class()? == NAME_CLASS).then_some(())?;
                        let text = match self.read(read_string)? {
                            FieldString::Empty => "",
                            FieldString::Own(text) => std::str::from_utf8(text).ok()?,
                            FieldString::Listed => return None,
                        };
                        self.read(read_number)?;
                        if id == NAME_AREA {
                            name = Some(text.to_owned());
                        }
                    }
                    "UGS::RM_one_int_record_area" => {
                        self.read(read_number)?;
                    }
                    "UGS::RM_int_record_area" => {
                        self.list(|items| items.read(read_number))?;
                    }
                    "UGS::RM_double_record_area" => {
                        self.list(Self::scalars::<1>)?;
                    }
                    _ => return None,
                }
            }
        }
        let kind = self.read(read_short)?;
        let subtype = self.read(read_short)?;
        let state = self.read(read_short)?;
        self.read(read_short)?;
        Some(Head {
            name,
            links,
            kind,
            subtype,
            state,
        })
    }

    /// Goes to the one place where `marker` stands behind the fields that are
    /// read.
    pub(super) fn go_to(&mut self, marker: &[u8]) -> Option<()> {
        let rest = self.bytes.get(self.at..)?;
        let mut found = super::scan::prefix_matches(rest, marker);
        let place = found.next()?;
        found.next().is_none().then_some(())?;
        self.at = self.at.checked_add(place)?;
        Some(())
    }

    /// Whether the fields that are read fill the object.
    pub(super) fn at_end(&self) -> bool {
        self.at == self.bytes.len()
    }

    fn chain_classes(&mut self) -> Option<Vec<&'a str>> {
        let mut classes = Vec::new();
        while *self.bytes.get(self.at)? != NO_OBJECT {
            classes.push(self.class()?);
        }
        self.byte()?;
        Some(classes)
    }
}
