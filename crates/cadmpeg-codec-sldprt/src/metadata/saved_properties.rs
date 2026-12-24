// SPDX-License-Identifier: Apache-2.0
//! The records of a saved property set, which a block member stores as XML and
//! a compound stream as an MS-OLEPS property set stream.

mod oleps;
mod xml;

use std::mem::size_of;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{AttributeId, IdentityKey, IdentityNamespace};
use cadmpeg_ir::Exactness;

use crate::container::Section;

/// The property set that holds the saved properties of its owner.
pub(super) const USER_DEFINED_FMTID: &str = "D5CDD505-2E9C-101B-9397-08002B2CF9AE";

/// The last identifier that names no user property: 0 is the dictionary and
/// 1 the codepage.
const LAST_RESERVED_PID: u32 = 1;

/// The root element of an owner's XML form.
pub(super) struct Root {
    pub(super) name: &'static str,
    pub(super) namespace: &'static str,
}

/// What a property record stores.
#[derive(Clone)]
pub(super) enum Stored {
    Scalar {
        kind: &'static str,
        value: AttributeValue,
    },
    /// The `empty` or `null` form, which states a property with no value.
    Nil(&'static str),
    /// A form that is not read.
    Unread,
}

impl Stored {
    fn scalar(kind: &'static str, value: impl Into<Option<AttributeValue>>) -> Self {
        value
            .into()
            .map_or(Self::Unread, |value| Self::Scalar { kind, value })
    }
}

#[derive(Clone)]
struct SavedValue {
    pid: u32,
    stored: Stored,
    /// Whether the value is the saved result of a formula.
    formula: bool,
}

#[derive(Clone)]
struct Alias {
    name: String,
    pid: u32,
}

/// The records of one property set, in stored order.
#[derive(Default)]
pub(super) struct Table {
    values: Vec<SavedValue>,
    aliases: Vec<Alias>,
}

/// The property that a name selects.
pub(super) struct Property<'a> {
    pub(super) name: &'a str,
    pub(super) pid: u32,
    pub(super) kind: &'static str,
    pub(super) value: Option<&'a AttributeValue>,
    pub(super) formula: bool,
}

/// What one name of a property set selects.
pub(super) enum Selection<'a> {
    Property(Property<'a>),
    /// The name states this identifier, whose value is absent or not read.
    Unusable(u32),
    /// The name states more than one identifier.
    SeveralIdentifiers,
    /// The name states this identifier, which more than one record has.
    SeveralValues(u32),
}

/// The property set of `owner`. `root` is the root element of its XML form.
pub(super) fn table(
    ctx: &DecodeContext<'_>,
    owner: Section<'_>,
    root: &Root,
) -> Result<Table, CodecError> {
    match owner {
        Section::Block(_) => xml::table(ctx, owner.payload(), root),
        Section::Compound(_) => oleps::table(ctx, owner.payload()),
    }
}

impl Table {
    /// Each name of the set, in name order, and what it selects.
    pub(super) fn selections(&mut self) -> impl Iterator<Item = (&str, Selection<'_>)> {
        self.values.sort_by_key(|value| value.pid);
        self.aliases
            .sort_by(|left, right| left.name.cmp(&right.name).then(left.pid.cmp(&right.pid)));
        let values = &self.values;
        self.aliases
            .chunk_by(|left, right| left.name == right.name)
            .map(|same| {
                let Alias { name, pid } = &same[0];
                (name.as_str(), selection(values, name, *pid, same))
            })
    }
}

/// What `name` selects from `values`, in identifier order. `aliases` holds
/// the entries of the name, of which the first states `pid`.
fn selection<'a>(
    values: &'a [SavedValue],
    name: &'a str,
    pid: u32,
    aliases: &[Alias],
) -> Selection<'a> {
    if aliases.iter().any(|alias| alias.pid != pid) {
        return Selection::SeveralIdentifiers;
    }
    let start = values.partition_point(|value| value.pid < pid);
    let stop = values.partition_point(|value| value.pid <= pid);
    match &values[start..stop] {
        [_, _, ..] => Selection::SeveralValues(pid),
        [value] if pid > LAST_RESERVED_PID => {
            let (kind, scalar) = match &value.stored {
                Stored::Scalar { kind, value } => (*kind, Some(value)),
                Stored::Nil(kind) => (*kind, None),
                Stored::Unread => return Selection::Unusable(pid),
            };
            Selection::Property(Property {
                name,
                pid,
                kind,
                value: scalar,
                formula: value.formula,
            })
        }
        _ => Selection::Unusable(pid),
    }
}

/// What the attribute of a property states.
pub(super) struct Statement {
    pub(super) namespace: IdentityNamespace,
    /// The annotation tag, before the stored type.
    pub(super) family: &'static str,
    pub(super) name: String,
    pub(super) values: Vec<AttributeValue>,
}

/// The document attribute that states `property` of the carrier `owner`.
pub(super) fn attribute(
    ctx: &DecodeContext<'_>,
    owner: Section<'_>,
    property: &Property<'_>,
    statement: Statement,
    annotations: &mut Annotations,
) -> Result<SourceAttribute, CodecError> {
    let id = AttributeId::compose(
        &statement.namespace,
        IdentityKey::from(owner.ordinal())
            .colon(property.pid)
            .colon(IdentityKey::encode_segment(property.name)),
    );
    let tag = format!("{}:{}", statement.family, property.kind);
    let text = statement
        .values
        .iter()
        .map(|value| match value {
            AttributeValue::String(text) | AttributeValue::Reference(text) => text.len(),
            _ => 0,
        })
        .sum::<usize>();
    let records =
        size_of::<SourceAttribute>() + statement.values.len() * size_of::<AttributeValue>();
    ctx.retain_bytes(
        u64_from_index(id.as_str().len() + tag.len() + statement.name.len() + text + records),
        "retain saved property",
    )?;
    ctx.charge_entities(1, "admit saved property")?;
    crate::annotations::note(
        annotations,
        &id,
        owner.source_stream(),
        None,
        &tag,
        Exactness::ByteExact,
    )?;
    Ok(SourceAttribute {
        id,
        target: AttributeTarget::Document.into(),
        name: statement.name,
        values: statement.values.into_iter().map(Some).collect(),
    })
}

#[cfg(test)]
pub(in crate::metadata) mod tests;
