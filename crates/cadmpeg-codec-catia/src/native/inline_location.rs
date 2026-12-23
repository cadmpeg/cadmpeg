// SPDX-License-Identifier: Apache-2.0
//! The nodes of a location that is a tree of inline records (`catia.md` §7.7).

use cadmpeg_core::decode::View;

use super::named_records::NamedRecord;
use crate::naming_report::ReportKey;
use crate::wire::tokens::{entity_identity, read_catalog_entry};

/// The octets of the longest key.
// resource-cap: MAX_KEY_OCTETS = 1
const MAX_KEY_OCTETS: u32 = 1024;
const OWNER: u8 = 0x10;
const NULL: u8 = 0xfe;
const ENTITY: u8 = 0xea;
const LINK: u8 = 0x80;
/// The identity tokens of zero and one.
const ZERO: u8 = 0x81;
const ONE: u8 = 0x82;
/// The end of an object record with one field, which has a reference group and
/// a parameter group.
const TWO_GROUPS: u8 = 0x06;

/// One node of a location.
#[derive(Debug, PartialEq)]
pub(crate) struct LocationNode {
    /// The record that makes the entity of the node. `None` for faces that
    /// merge.
    pub(crate) entity: Option<u32>,
    pub(crate) key: ReportKey,
    /// The records of the nodes that this one derives from.
    pub(crate) children: Vec<u32>,
}

/// The node that `record` stores: the entity and the children in the object
/// record, and the key in the entity record.
pub(crate) fn read(record: &NamedRecord<'_>) -> Option<LocationNode> {
    node(
        record.object.inline_body.as_deref()?,
        record.entity.inline_body()?,
        record.entity.entity_id,
    )
}

fn node(object: &[u8], entity: &[u8], entity_id: u32) -> Option<LocationNode> {
    let (schema, sources, children) = links(&mut View::over_retained(object))?;
    let (named, key) = key(&mut View::over_retained(entity), entity_id)?;
    (schema == named).then_some(())?;
    let entity = match sources.as_slice() {
        [] => None,
        [entity] => Some(*entity),
        _ => return None,
    };
    Some(LocationNode {
        entity,
        key,
        children,
    })
}

type Schema = [u32; 2];

/// `[10] [FE] <owner> 82 <schema> <group> <group> 06`.
fn links(view: &mut View<'_>) -> Option<(Schema, Vec<u32>, Vec<u32>)> {
    for mark in [OWNER, NULL] {
        if view.unread().first() == Some(&mark) {
            view.skip(1)?;
        }
    }
    identity(view)?;
    fixed(view, &[ONE])?;
    let schema = schema(view)?;
    let sources = group(view)?;
    let children = group(view)?;
    fixed(view, &[TWO_GROUPS])?;
    view.is_empty().then_some((schema, sources, children))
}

/// `<count> <identity>{count}`.
fn group(view: &mut View<'_>) -> Option<Vec<u32>> {
    let count = identity(view)?;
    view.counted(u64::from(count), 1)?;
    (0..count).map(|_| identity(view)).collect()
}

/// `03 <field> <member> EA <identity:u32le> 82 81 00 82 [80 <u32le> 00]
/// <schema> 81 81 81 81 <count> <octet>{count}`, where each octet is an
/// identity token. Other parts follow.
fn key(view: &mut View<'_>, entity_id: u32) -> Option<(Schema, ReportKey)> {
    fixed(view, &[3])?;
    let [field, _] = schema(view)?;
    fixed(view, &[ENTITY])?;
    (view.u32_le()? == entity_id).then_some(())?;
    fixed(view, &[ONE, ZERO, 0, ONE])?;
    if view.unread().first() == Some(&LINK) {
        identity(view)?;
        fixed(view, &[0])?;
    }
    let schema = schema(view)?;
    (schema[1] == field).then_some(())?;
    fixed(view, &[ZERO; 4])?;
    let count = identity(view).filter(|count| *count <= MAX_KEY_OCTETS)?;
    view.counted(u64::from(count), 1)?;
    let stored = (0..count)
        .map(|_| u8::try_from(identity(view)?).ok())
        .collect::<Option<Vec<_>>>()?;
    Some((schema, ReportKey::read(&stored)?))
}

fn schema(view: &mut View<'_>) -> Option<Schema> {
    Some([read_catalog_entry(view)?, read_catalog_entry(view)?])
}

fn identity(view: &mut View<'_>) -> Option<u32> {
    let (identity, length) = entity_identity(view.unread(), 0)?;
    view.skip(length)?;
    Some(identity)
}

fn fixed(view: &mut View<'_>, bytes: &[u8]) -> Option<()> {
    (view.take(bytes.len())? == bytes).then_some(())
}

#[cfg(test)]
mod tests;
