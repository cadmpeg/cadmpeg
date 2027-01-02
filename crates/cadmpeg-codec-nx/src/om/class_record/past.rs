// SPDX-License-Identifier: Apache-2.0
//! An object that holds one whose field list is not known (`siemens_nx.md` §3.4
//! "**Version objects.**").

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    read_byte, read_link, read_number, read_om_scalar, read_short, Reader, Record, Step, Unread,
    Value, NO_OBJECT, OPTIONAL_POINTER,
};
use crate::om::class_fields::{Kind, SectionClasses, Shape};

/// The most fields behind an object that is passed without its field list. A
/// direction on a plane has seven.
// resource-cap: MAX_FIELDS_BEHIND = 2
const MAX_FIELDS_BEHIND: usize = 32;

/// Why an object does not read past the object that it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::om) enum PastUnread<'a> {
    Object(Unread<'a>),
    /// No length, or more than one, of the object of this class lets the fields
    /// behind it end at the last byte.
    Length(&'a str),
}

/// Reads `bytes` as the object `own` of `class`. An object that it holds may be
/// one of the class `passed`, or of a class with this base, whose field list is
/// not known. The length of that object is the one that lets the fields behind
/// it end at the last byte. Gives whether there is such an object.
pub(in crate::om) fn read_past<'a>(
    classes: &SectionClasses<'a>,
    class: usize,
    own: usize,
    bytes: &[u8],
    passed: &str,
) -> Result<(Record, bool), PastUnread<'a>> {
    let mut reader = Reader::new(own, bytes, true);
    let unread = match reader.read(classes, class) {
        Ok(()) if reader.at == bytes.len() => return Ok((Record(reader.objects), false)),
        Ok(()) => return Err(PastUnread::Object(Unread::Form)),
        Err(unread) => unread,
    };
    let Unread::Class(_) = unread else {
        return Err(PastUnread::Object(unread));
    };
    // The last object is the one whose class has no list.
    let open = reader.objects.last().map(|object| object.class);
    let open = open.filter(|class| classes.has_base(*class, passed));
    let Some(open) = open else {
        return Err(PastUnread::Object(unread));
    };
    let behind = reader
        .behind(classes)
        .map_err(|class| PastUnread::Object(class.map_or(unread, Unread::Class)))?;
    let mut ends = (reader.at..=bytes.len()).filter_map(|at| reader.single_values(at, &behind));
    let (Some(values), None) = (ends.next(), ends.next()) else {
        return Err(PastUnread::Length(classes.name(open).unwrap_or_default()));
    };
    drop(ends);
    for ((object, _), value) in behind.iter().zip(values) {
        reader.objects[*object].values.push(value);
    }
    Ok((Record(reader.objects), true))
}

impl Reader<'_> {
    /// The fields that are left, each with the place of its object. An error
    /// names a class whose field list is not known. It names none where the
    /// fields are too many, or where one has no fixed number of values, so that
    /// the work for one end has a limit that the file cannot move.
    fn behind<'a>(
        &self,
        classes: &SectionClasses<'a>,
    ) -> Result<Vec<(usize, Kind)>, Option<&'a str>> {
        let mut behind = Vec::new();
        for step in self.steps.iter().rev() {
            let Step::Fields { object, next } = step else {
                return Err(None);
            };
            let class = self.objects.get(*object).ok_or(None)?.class;
            let (stored, unknown) = classes.known(class);
            if unknown.is_some() {
                return Err(unknown);
            }
            for field in stored.get(*next..).unwrap_or_default() {
                let fixed = field.shape == Shape::One
                    && !matches!(field.kind, Kind::String | Kind::Topology)
                    && classes.name(field.owner) != Some(OPTIONAL_POINTER);
                if !fixed || behind.len() == MAX_FIELDS_BEHIND {
                    return Err(None);
                }
                behind.push((*object, field.kind));
            }
        }
        Ok(behind)
    }

    /// The values of `fields` from `at` on, where the last one ends at the last
    /// byte. None of them holds an object.
    fn single_values(&self, mut at: usize, fields: &[(usize, Kind)]) -> Option<Vec<Value>> {
        let values = fields
            .iter()
            .map(|(_, kind)| self.single_value(&mut at, *kind))
            .collect::<Option<Vec<_>>>()?;
        (at == self.bytes.len()).then_some(values)
    }

    fn single_value(&self, at: &mut usize, kind: Kind) -> Option<Value> {
        let bytes = self.bytes;
        Some(match kind {
            Kind::Truth => Value::Truth(match read_byte(bytes, at)? {
                0 => false,
                1 => true,
                _ => return None,
            }),
            Kind::Byte => Value::Number(i64::from(read_byte(bytes, at)?)),
            Kind::Short => Value::Number(read_short(bytes, at)?),
            Kind::Number => Value::Number(read_number(bytes, at)?),
            Kind::Real => Value::Real(read_om_scalar(bytes, at)?),
            Kind::Link | Kind::Id => Value::Link(read_link(bytes, at, self.own)?),
            Kind::Held if read_byte(bytes, at)? == NO_OBJECT => Value::Held(None),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests;
