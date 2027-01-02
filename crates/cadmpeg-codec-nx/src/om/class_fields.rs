// SPDX-License-Identifier: Apache-2.0
//! The fields that the objects of a class store, by the field list of the
//! class and the lists of its bases (`siemens_nx.md` §3.4).
//!
//! A list applies where it gives the signature that the section states for the
//! class. A new release that changes a class needs a new row in the table.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use twox_hash::XxHash32;

use super::registry::{class_registry_layout, registry_token_at};
use super::{Section, TypeDefinition};

mod table;

const NAMESPACE: &str = "UGS::";
/// The one field of this class is the object ID, which stands in the list of
/// the object IDs and not in the object.
const TAGGED: &str = "UGS::OM::TaggedObject";

/// What a field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Truth,
    Short,
    Number,
    /// A link to an object.
    Link,
    /// An object that stands in the field itself.
    Held,
    Real,
    Byte,
    /// A link to an object with an object ID.
    Id,
    /// A text that the class can hold for several objects.
    String,
    /// The body, the node, and the class of a topological entity.
    Topology,
}

impl Kind {
    /// The type that `word` of the table names.
    fn of_word(word: &str) -> Option<Self> {
        Some(match word {
            "truth" => Self::Truth,
            "short" => Self::Short,
            "number" => Self::Number,
            "link" => Self::Link,
            "held" => Self::Held,
            "real" => Self::Real,
            "byte" => Self::Byte,
            "id" => Self::Id,
            "string" => Self::String,
            "topology" => Self::Topology,
            _ => return None,
        })
    }

    /// The type number in a signature.
    const fn number(self) -> u32 {
        match self {
            Self::Truth => 0,
            Self::Short => 2,
            Self::Number => 3,
            Self::Link | Self::Held => 4,
            Self::Real => 6,
            Self::Byte => 7,
            Self::Id => 9,
            Self::String => 13,
            Self::Topology => 17,
        }
    }
}

/// How many values a field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    One,
    /// The object states the length.
    List,
    Array(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Field {
    /// The name of an optional field, where the types do not tell which one
    /// of the class a value is for.
    name: Option<&'static str>,
    pub(super) kind: Kind,
    pub(super) shape: Shape,
    /// The object has no place for the field. One that has it states it in a
    /// chain of `UGS::OM::OptAttValue` objects.
    optional: bool,
}

/// The fields of a row of the table. `None` for a row that is not in its form.
fn parse(row: &'static str) -> Option<Vec<Field>> {
    let mut fields = Vec::new();
    for word in row.split(' ') {
        let (word, copies) = match word.split_once('*') {
            Some((word, copies)) => (word, copies.parse().ok()?),
            None => (word, 1),
        };
        let (name, form) = match word.split_once(':') {
            Some((name, form)) => (Some(name), form),
            None => (None, word),
        };
        let (form, optional) = match form.strip_suffix('?') {
            Some(form) => (form, true),
            None => (form, false),
        };
        let (kind, shape) = match form.split_once('[') {
            None => (form, Shape::One),
            Some((kind, "]")) => (kind, Shape::List),
            Some((kind, length)) => (kind, Shape::Array(length.strip_suffix(']')?.parse().ok()?)),
        };
        let field = Field {
            name,
            kind: Kind::of_word(kind)?,
            shape,
            optional,
        };
        fields.extend(std::iter::repeat_n(field, copies));
    }
    Some(fields)
}

/// The second half of the signature of a class.
type Signature = [u8; 4];

/// The hash of the own fields of a class: the XXH32 of a run of words for each
/// field.
fn signature(fields: &[Field]) -> Signature {
    const HELD: u32 = 0x1_0000;
    const OPTIONAL: u32 = 0x8000;
    /// The length of a list, because the class does not fix it.
    const OPEN_LENGTH: u32 = u32::MAX;
    let mut bytes = Vec::new();
    for field in fields {
        let (values, length) = match field.shape {
            Shape::One => (1, None),
            Shape::List => (1, Some(OPEN_LENGTH)),
            Shape::Array(length) => (length, Some(length)),
        };
        // An optional field has no value at its place.
        let values = if field.optional { 0 } else { values };
        let held = if field.kind == Kind::Held { HELD } else { 0 };
        let optional = if field.optional { OPTIONAL } else { 0 };
        for word in [values, field.kind.number(), held | optional]
            .into_iter()
            .chain(length)
        {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    XxHash32::oneshot(0, &bytes).to_le_bytes()
}

/// The field lists of the table by the class.
static LISTS: LazyLock<BTreeMap<&str, (Signature, Vec<Field>)>> = LazyLock::new(|| {
    let lists = table::ROWS.iter().filter_map(|(class, row)| {
        let fields = parse(row)?;
        Some((*class, (signature(&fields), fields)))
    });
    lists.collect()
});

/// The own fields of `class` where it states `stated` as their hash. `None`
/// for a class whose fields are not known.
fn own_fields(class: &str, stated: Signature) -> Option<&'static [Field]> {
    if stated == signature(&[]) {
        return Some(&[]);
    }
    let (known, fields) = LISTS.get(class.strip_prefix(NAMESPACE)?)?;
    (*known == stated).then_some(fields.as_slice())
}

/// A field that the objects of a class store.
#[derive(Debug, Clone, Copy)]
pub(super) struct StoredField {
    /// The place of the class that declares it: the class of the object or one
    /// of its bases.
    pub(super) owner: usize,
    pub(super) kind: Kind,
    pub(super) shape: Shape,
}

/// The fields that an object of a class stores.
struct Stored {
    /// The fields up to the first class whose list is not known.
    fields: Vec<StoredField>,
    /// The place of that class.
    unknown: Option<usize>,
}

struct Class<'a> {
    name: &'a str,
    /// The place of the base class.
    base: Option<usize>,
    own: Option<&'static [Field]>,
    /// The stored fields, those of the first base first. Only a class that has
    /// an object gets them, because each class of a chain of bases has a list
    /// of its own.
    stored: OnceCell<Stored>,
}

/// The most classes from a class to its first base. The longest chain of
/// `nist_ctc_03_asme1_nx1980_rc.prt` has 15.
// resource-cap: MAX_CLASS_DEPTH = 2
const MAX_CLASS_DEPTH: usize = 32;

/// The classes of a section and the optional fields that it declares.
pub(crate) struct SectionClasses<'a> {
    classes: Vec<Class<'a>>,
    /// The first place of each class name, without its `UGS::`.
    places: BTreeMap<&'a str, usize>,
    /// The name and the class of each optional field. Empty where they do not
    /// read.
    members: Vec<(&'a str, usize)>,
}

impl<'a> SectionClasses<'a> {
    /// The classes of `section`, whose bytes are `bytes`. `None` for a registry
    /// without the signatures of its classes.
    pub(crate) fn of(section: &Section<'a>, bytes: &'a [u8]) -> Option<Self> {
        let last = section.types.last()?;
        let length = [1, last.name.len(), last.registry_tail.len()];
        let end = length
            .into_iter()
            .try_fold(last.offset, usize::checked_add)?;
        let members = bytes.get(end.checked_sub(section.offset)?..)?;
        Self::read(&section.types, members)
    }

    /// `members` starts behind the last one of `types`.
    pub(crate) fn read(types: &[TypeDefinition<'a>], members: &'a [u8]) -> Option<Self> {
        let layouts = types
            .iter()
            .map(|class| class_registry_layout(class.registry_tail))
            .collect::<Option<Vec<_>>>()?;
        let mut classes = Vec::new();
        let mut places = BTreeMap::new();
        for (place, (class, layout)) in types.iter().zip(&layouts).enumerate() {
            let own = layout.schema_fingerprint.last_chunk();
            classes.push(Class {
                name: class.name,
                base: layout
                    .base_class
                    .and_then(|base| usize::try_from(base.get()).ok()?.checked_sub(1)),
                own: own.and_then(|stated| own_fields(class.name, *stated)),
                stored: OnceCell::new(),
            });
            if let Some(name) = class.name.strip_prefix(NAMESPACE) {
                places.entry(name).or_insert(place);
            }
        }
        // The number behind the last class counts the members and one more.
        let members = layouts
            .last()
            .and_then(|last| usize::try_from(last.reference.get()).ok()?.checked_sub(1))
            .and_then(|count| read_members(members, count))
            .unwrap_or_default();
        Some(Self {
            classes,
            places,
            members,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.classes.len()
    }

    pub(super) fn name(&self, class: usize) -> Option<&'a str> {
        Some(self.classes.get(class)?.name)
    }

    /// The place of the class `name`, without its `UGS::`.
    pub(super) fn place(&self, name: &str) -> Option<usize> {
        self.places.get(name).copied()
    }

    /// Whether `class` is the class `name`, without its `UGS::`, or has it as a
    /// base.
    pub(super) fn has_base(&self, class: usize, name: &str) -> bool {
        let Some(wanted) = self.place(name) else {
            return false;
        };
        std::iter::successors(Some(class), |place| self.classes.get(*place)?.base)
            .take(MAX_CLASS_DEPTH)
            .any(|place| place == wanted)
    }

    /// The fields that an object of `class` stores. An error names the class
    /// whose field list is not known.
    #[cfg(test)]
    pub(super) fn stored(&self, class: usize) -> Result<&[StoredField], &'a str> {
        match self.known(class) {
            (fields, None) => Ok(fields),
            (_, Some(unknown)) => Err(unknown),
        }
    }

    /// The fields of an object of `class` up to the first class whose field
    /// list is not known, and the name of that class.
    pub(super) fn known(&self, class: usize) -> (&[StoredField], Option<&'a str>) {
        let Some(known) = self.classes.get(class) else {
            return (&[], None);
        };
        let stored = known.stored.get_or_init(|| self.stored_fields(class));
        let unknown = stored.unknown;
        (
            &stored.fields,
            unknown.map(|unknown| self.name(unknown).unwrap_or_default()),
        )
    }

    fn stored_fields(&self, class: usize) -> Stored {
        let mut bases = Vec::new();
        let mut next = Some(class);
        while let Some(place) = next {
            // The bases make a ring, are too many, or are not declared.
            let base = self
                .classes
                .get(place)
                .filter(|_| bases.len() < MAX_CLASS_DEPTH);
            let Some(base) = base else {
                return Stored {
                    fields: Vec::new(),
                    unknown: Some(class),
                };
            };
            bases.push((place, base));
            next = base.base;
        }
        let mut stored = Vec::new();
        for (owner, class) in bases.into_iter().rev() {
            let Some(fields) = class.own else {
                return Stored {
                    fields: stored,
                    unknown: Some(owner),
                };
            };
            if class.name != TAGGED {
                let fields = fields.iter().filter(|field| !field.optional);
                stored.extend(fields.map(|field| StoredField {
                    owner,
                    kind: field.kind,
                    shape: field.shape,
                }));
            }
        }
        Stored {
            fields: stored,
            unknown: None,
        }
    }

    /// Whether the optional field `member` of the section is a link or a held
    /// object. `None` where its class has no such field, or has both and the
    /// table does not name them.
    pub(super) fn pointer_kind(&self, member: usize) -> Option<Kind> {
        let (name, owner) = *self.members.get(member)?;
        let name = name.strip_prefix("m_").unwrap_or(name);
        let pointers = || {
            let own = self.classes.get(owner)?.own?;
            Some(own.iter().filter(|field| {
                field.optional
                    && field.shape == Shape::One
                    && matches!(field.kind, Kind::Link | Kind::Held)
            }))
        };
        if let Some(named) = pointers()?.find(|field| field.name == Some(name)) {
            return Some(named.kind);
        }
        let mut kinds = pointers()?.filter(|field| field.name.is_none());
        let first = kinds.next()?.kind;
        kinds.all(|field| field.kind == first).then_some(first)
    }
}

/// Reads `count` members, each `owner:token, length:u8, name[length - 1],
/// code:token`, and gives the name and the place of the class.
fn read_members(bytes: &[u8], count: usize) -> Option<Vec<(&str, usize)>> {
    let mut at = 0_usize;
    let mut members = Vec::new();
    for _ in 0..count {
        let owner = registry_token_at(bytes, at)?;
        at = at.checked_add(owner.width())?;
        let length = usize::from(*bytes.get(at)?);
        let name = bytes.get(at.checked_add(1)?..at.checked_add(length)?)?;
        at = at.checked_add(length)?;
        at = at.checked_add(registry_token_at(bytes, at)?.width())?;
        let owner = usize::try_from(owner.value()).ok()?.checked_sub(1)?;
        members.push((std::str::from_utf8(name).ok()?, owner));
    }
    Some(members)
}

/// The signature half of the row of `class` in the table, or of a class
/// without fields.
#[cfg(test)]
pub(crate) fn row_signature(class: &str) -> Signature {
    let row = class
        .strip_prefix(NAMESPACE)
        .and_then(|name| LISTS.get(name));
    row.map_or_else(|| signature(&[]), |(known, _)| *known)
}

#[cfg(test)]
mod tests;
