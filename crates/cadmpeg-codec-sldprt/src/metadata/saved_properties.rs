// SPDX-License-Identifier: Apache-2.0
//! The records of a saved property set, which a block member stores as XML and
//! a compound stream as an MS-OLEPS property set stream.

mod oleps;
pub(crate) mod xml;

use std::mem::size_of;

use cadmpeg_container::property_set::{is_user_pid, PID_CODE_PAGE};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{AttributeId, IdentityKey, IdentityNamespace};
use cadmpeg_ir::Exactness;

use crate::container::Section;

pub(super) const USER_DEFINED_FMTID: &str = "D5CDD505-2E9C-101B-9397-08002B2CF9AE";

pub(super) const FORMULA_PID: u32 = 0x0100_0000;

pub(super) struct Root {
    pub(super) name: &'static str,
    pub(super) namespace: &'static str,
}

#[derive(Clone)]
pub(super) enum Stored {
    Scalar {
        kind: &'static str,
        value: AttributeValue,
    },
    Nil(&'static str),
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
    formula: bool,
}

#[derive(Clone)]
struct Alias {
    name: String,
    pid: u32,
}

#[derive(Default)]
pub(super) struct Table {
    values: Vec<SavedValue>,
    aliases: Vec<Alias>,
    pub(super) utf16_damaged: bool,
}

pub(super) struct Property<'a> {
    pub(super) name: &'a str,
    pub(super) pid: u32,
    pub(super) kind: &'static str,
    pub(super) value: Option<&'a AttributeValue>,
    pub(super) formula: bool,
}

pub(super) enum Selection<'a> {
    Property(Property<'a>),
    Unusable(u32),
    SeveralIdentifiers,
    SeveralValues(u32),
}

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

    pub(super) fn unnamed_pids(&self) -> Vec<u32> {
        let named = |pid: u32| self.aliases.iter().any(|alias| alias.pid == pid);
        let mut unnamed: Vec<u32> = self
            .values
            .iter()
            .map(|value| value.pid)
            .filter(|&pid| is_user_pid(pid))
            .filter(|&pid| !named(pid) && (pid & FORMULA_PID == 0 || !named(pid & !FORMULA_PID)))
            .collect();
        unnamed.sort_unstable();
        unnamed.dedup();
        unnamed
    }
}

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
        [value] if pid > PID_CODE_PAGE => {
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

pub(super) struct Statement {
    pub(super) namespace: IdentityNamespace,
    pub(super) family: &'static str,
    pub(super) name: String,
    pub(super) values: Vec<AttributeValue>,
}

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
    let mut text = 0_usize;
    for value in &statement.values {
        if let AttributeValue::String(s) | AttributeValue::Reference(s) = value {
            text = text
                .checked_add(s.len())
                .ok_or_else(|| CodecError::malformed("saved property text length overflow"))?;
        }
    }
    let records = statement
        .values
        .len()
        .checked_mul(size_of::<AttributeValue>())
        .and_then(|values| size_of::<SourceAttribute>().checked_add(values))
        .ok_or_else(|| CodecError::malformed("saved property record size overflow"))?;
    let total = id
        .as_str()
        .len()
        .checked_add(tag.len())
        .and_then(|n| n.checked_add(statement.name.len()))
        .and_then(|n| n.checked_add(text))
        .and_then(|n| n.checked_add(records))
        .ok_or_else(|| CodecError::malformed("saved property total size overflow"))?;
    ctx.retain_bytes(u64_from_index(total), "retain saved property")?;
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
        values: statement.values.into_iter().map(Some).collect(),
        ..SourceAttribute::new(id, AttributeTarget::Document.into(), statement.name)
    })
}

pub(super) fn append_summary(
    ctx: &DecodeContext<'_>,
    owner: Section<'_>,
    out: &mut Vec<SourceAttribute>,
    annotations: &mut Annotations,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    if matches!(owner, Section::Compound(_))
        && owner.name().is_some_and(|name| {
            matches!(
                name.trim_start_matches('\u{5}'),
                "SummaryInformation" | "DocumentSummaryInformation"
            )
        })
    {
        return oleps::append_summary(ctx, owner, out, annotations, losses);
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::metadata) mod tests;
