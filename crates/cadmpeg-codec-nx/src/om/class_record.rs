// SPDX-License-Identifier: Apache-2.0
//! An object of a section as the values of its fields (`siemens_nx.md` §3.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;

use super::class_fields::{Kind, SectionClasses, Shape};
use super::field_forms::{read_list, read_string, NO_OBJECT};
use super::model_objects::{read_model_ref, read_om_scalar, ModelRef};
use super::number_token::{read_index, read_number, read_short};
use super::reference_index::PayloadIndexToken;

/// The class of an optional value that is a link or a held object. Its first
/// base states which optional field it is.
const OPTIONAL_POINTER: &str = "UGS::OM::OptPointerValue";

/// Why an object does not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Unread<'a> {
    /// The field list of this class is not known.
    Class(&'a str),
    /// The bytes do not have the form that the field lists give.
    Form,
}

/// What a link field names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Link {
    Null,
    /// An object of the same section.
    Object(usize),
    /// A link row of the section.
    Row(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Value {
    Truth(bool),
    Number(i64),
    Real(f64),
    Link(Link),
    /// The place of the held object in the record.
    Held(Option<usize>),
    List(Vec<Self>),
    /// A value that no reader uses: a text, or a topological entity.
    Passed,
}

#[derive(Debug, PartialEq)]
struct Object {
    class: usize,
    /// A value for each of the stored fields of the class.
    values: Vec<Value>,
}

/// The first object is the record itself, the others are the objects that it
/// holds.
#[derive(Debug, PartialEq)]
pub(super) struct Record(Vec<Object>);

/// The values of one object of a record.
#[derive(Clone, Copy)]
pub(super) struct Fields<'r, 'a> {
    classes: &'r SectionClasses<'a>,
    record: &'r Record,
    object: usize,
}

impl Record {
    pub(super) fn fields<'r, 'a>(&'r self, classes: &'r SectionClasses<'a>) -> Fields<'r, 'a> {
        Fields {
            classes,
            record: self,
            object: 0,
        }
    }
}

impl<'r, 'a> Fields<'r, 'a> {
    /// The name of the class without its `UGS::`.
    pub(super) fn class(self) -> Option<&'a str> {
        let class = self.record.0.get(self.object)?.class;
        self.classes.name(class)?.strip_prefix("UGS::")
    }

    /// The values of the fields that `class`, the class of the object or one
    /// of its bases, declares.
    pub(super) fn own(self, class: &str) -> Option<&'r [Value]> {
        let (values, count) = self.own_read(class)?;
        (values.len() == count).then_some(values)
    }

    /// The values of these fields that were read, and the count of the fields.
    /// A record of [`read_known`] can end before the last one.
    pub(super) fn own_read(self, class: &str) -> Option<(&'r [Value], usize)> {
        let object = self.record.0.get(self.object)?;
        let owner = self.classes.place(class)?;
        let (stored, _) = self.classes.known(object.class);
        let start = stored.iter().position(|field| field.owner == owner)?;
        let fields = stored.get(start..)?;
        let count = fields
            .iter()
            .take_while(|field| field.owner == owner)
            .count();
        let values = object.values.get(start..)?;
        Some((values.get(..count).unwrap_or(values), count))
    }

    /// The object that the field `value` of this record holds.
    pub(super) fn held(self, value: &Value) -> Option<Self> {
        match value {
            Value::Held(Some(object)) => Some(Self {
                object: *object,
                ..self
            }),
            _ => None,
        }
    }
}

/// What is still to be read. A held object can hold others, so the open objects
/// stand in a list and not in the calls of a function.
enum Step {
    /// The fields of an object from this one on.
    Fields { object: usize, next: usize },
    /// The values of the last field of an object that are left.
    Values {
        object: usize,
        kind: Kind,
        left: usize,
    },
}

struct Reader<'r> {
    bytes: &'r [u8],
    at: usize,
    own: usize,
    /// Whether the fields before a class without a list are read.
    partly: bool,
    objects: Vec<Object>,
    steps: Vec<Step>,
}

/// Reads the object of `class` at the start of `bytes` and gives the bytes that
/// it takes. Its links count from `own`, the object of the section that the
/// bytes belong to.
pub(super) fn read_prefix<'a>(
    classes: &SectionClasses<'a>,
    class: usize,
    own: usize,
    bytes: &[u8],
) -> Result<(Record, usize), Unread<'a>> {
    let mut reader = Reader::new(own, bytes, false);
    reader.read(classes, class)?;
    Ok((Record(reader.objects), reader.at))
}

/// Reads `bytes` as the object `own` of `class`.
pub(super) fn read<'a>(
    classes: &SectionClasses<'a>,
    class: usize,
    own: usize,
    bytes: &[u8],
) -> Result<Record, Unread<'a>> {
    let (record, end) = read_prefix(classes, class, own, bytes)?;
    if end == bytes.len() {
        Ok(record)
    } else {
        Err(Unread::Form)
    }
}

impl<'r> Reader<'r> {
    fn new(own: usize, bytes: &'r [u8], partly: bool) -> Self {
        Self {
            bytes,
            at: 0,
            own,
            partly,
            objects: Vec::new(),
            steps: Vec::new(),
        }
    }

    /// Reads the object of `class` and the objects that it holds.
    fn read<'a>(&mut self, classes: &SectionClasses<'a>, class: usize) -> Result<(), Unread<'a>> {
        self.open(class);
        while let Some(step) = self.steps.pop() {
            match step {
                Step::Fields { object, next } => {
                    let class = self.objects[object].class;
                    let (stored, unknown) = classes.known(class);
                    let field = match (stored.get(next), unknown) {
                        (Some(field), None) => field,
                        (Some(field), Some(_)) if self.partly => field,
                        (_, Some(unknown)) => return Err(Unread::Class(unknown)),
                        (None, None) => continue,
                    };
                    self.steps.push(Step::Fields {
                        object,
                        next: next.checked_add(1).ok_or(Unread::Form)?,
                    });
                    let kind = if classes.name(field.owner) == Some(OPTIONAL_POINTER) {
                        self.pointer_kind(classes, object).ok_or(Unread::Form)?
                    } else {
                        field.kind
                    };
                    let value = match field.shape {
                        Shape::One => self.value(classes, kind),
                        Shape::List | Shape::Array(_) => self.values(object, kind, field.shape),
                    };
                    self.objects[object].values.push(value.ok_or(Unread::Form)?);
                }
                Step::Values { object, kind, left } => {
                    let Some(left) = left.checked_sub(1) else {
                        continue;
                    };
                    self.steps.push(Step::Values { object, kind, left });
                    let value = self.value(classes, kind).ok_or(Unread::Form)?;
                    let Some(Value::List(values)) = self.objects[object].values.last_mut() else {
                        return Err(Unread::Form);
                    };
                    values.push(value);
                }
            }
        }
        Ok(())
    }

    /// Adds an object of `class` whose fields are the next ones, and gives its
    /// place.
    fn open(&mut self, class: usize) -> usize {
        let object = self.objects.len();
        self.objects.push(Object {
            class,
            values: Vec::new(),
        });
        self.steps.push(Step::Fields { object, next: 0 });
        object
    }

    /// The type of the optional field that `object` states.
    fn pointer_kind(&self, classes: &SectionClasses<'_>, object: usize) -> Option<Kind> {
        match self.objects[object].values.last()? {
            Value::Link(Link::Row(member)) => classes.pointer_kind(usize::try_from(*member).ok()?),
            _ => None,
        }
    }

    fn values(&mut self, object: usize, kind: Kind, shape: Shape) -> Option<Value> {
        let left = match shape {
            Shape::One => 1,
            Shape::List => read_list(self.bytes, &mut self.at)?,
            Shape::Array(length) => usize::try_from(length).ok()?,
        };
        self.steps.push(Step::Values { object, kind, left });
        Some(Value::List(Vec::new()))
    }

    fn value(&mut self, classes: &SectionClasses<'_>, kind: Kind) -> Option<Value> {
        let (bytes, at) = (self.bytes, &mut self.at);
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
            Kind::String => {
                read_string(bytes, at)?;
                Value::Passed
            }
            Kind::Topology => {
                read_topology(bytes, at)?;
                Value::Passed
            }
            Kind::Held if *bytes.get(*at)? == NO_OBJECT => {
                *at = at.checked_add(1)?;
                Value::Held(None)
            }
            Kind::Held => {
                // The ordinal of the class stands in front of the fields.
                let class = read_index(bytes, at).filter(|class| *class < classes.len())?;
                Value::Held(Some(self.open(class)))
            }
        })
    }
}

fn read_byte(bytes: &[u8], at: &mut usize) -> Option<u8> {
    take_at(bytes, at, 1)?.first().copied()
}

/// Reads a link of the object `own`.
fn read_link(bytes: &[u8], at: &mut usize, own: usize) -> Option<Link> {
    const ROWS: std::ops::RangeInclusive<u8> = 0xf0..=0xf1;
    if ROWS.contains(bytes.get(*at)?) {
        let row = PayloadIndexToken::read(bytes.get(*at..)?)?;
        *at = at.checked_add(row.raw().len())?;
        return Some(Link::Row(row.value()));
    }
    Some(match read_model_ref(bytes, at, own)? {
        ModelRef::Null => Link::Null,
        ModelRef::Index(index) => Link::Object(index),
    })
}

/// The number of a body, the number of a node, and a class. All three are `01`
/// where the entity does not exist, and another class takes two bytes.
fn read_topology(bytes: &[u8], at: &mut usize) -> Option<()> {
    const NO_CLASS: u8 = 0x01;
    const CLASSES: std::ops::RangeInclusive<u8> = 0x90..=0x9f;
    read_number(bytes, at)?;
    read_number(bytes, at)?;
    match read_byte(bytes, at)? {
        NO_CLASS => Some(()),
        high if CLASSES.contains(&high) => read_byte(bytes, at).map(|_| ()),
        _ => None,
    }
}

pub(super) mod past;

#[cfg(test)]
mod tests;
