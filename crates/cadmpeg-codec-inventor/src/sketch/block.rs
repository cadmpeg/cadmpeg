// SPDX-License-Identifier: Apache-2.0
//! Sketch blocks ([spec §12](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#12-sketches)).
//!
//! A block definition lists the points, curves, and relations of the block in
//! the coordinates of the block. A block instance places a definition in its
//! sketch, and a member link gives one placed curve an identity that the
//! relations of that sketch can name.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{insert_unique, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform2;
use serde::{Deserialize, Serialize};

use super::read::{BlockFolder, ReadBlockInstance, ReadEntity};
use super::{
    block_curve_id, entity_id, PmDcSketchConstraintKind, PmDcSketchEntity, PmDcSketchEntityKind,
    SketchInventory, SketchProjection,
};
use crate::label::PmDcFeatureLabel;
use crate::pmdc::{
    parse_state_record, reference_list, PmDcContentHeader, PmDcReference, PmDcReferenceList,
};
use crate::record_identity::{Located, RecordPayload};
use crate::units::MM_PER_CM;

pub(crate) const DEFINITION_TYPE: [u8; 16] = [
    0xc4, 0xaa, 0xa4, 0x86, 0x5f, 0x4a, 0x91, 0x66, 0x25, 0xd4, 0xae, 0x83, 0xc3, 0x12, 0x2a, 0x26,
];
/// The folder that lists the block definitions of a part.
pub(crate) const FOLDER_TYPE: [u8; 16] = [
    0xd5, 0x26, 0x02, 0x22, 0x23, 0x4b, 0x0c, 0x07, 0xc3, 0x28, 0x15, 0x9f, 0xff, 0x50, 0x34, 0x32,
];
const PLACED_VALUE: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct BlockDefinitionPayload {
    save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    state: i32,
    count_value: u32,
    pub(crate) entities: PmDcReferenceList,
    pub(crate) transform: PmDcReference,
    pub(crate) direction: PmDcReference,
    values: [u32; 2],
    pub(crate) auxiliary: PmDcReferenceList,
    pub(crate) instances: PmDcReferenceList,
    /// The point of the definition that an instance is placed by.
    pub(crate) insertion: PmDcReference,
    guid: NativeBytes<[u8; 16]>,
    trailing: u32,
}

impl RecordPayload for BlockDefinitionPayload {
    const KIND: &'static str = "sketch-block-definition";
}

pub(crate) type PmDcBlockDefinition = Located<BlockDefinitionPayload>;

pub(crate) fn parse_definition(
    source: View<'_>,
    version: u8,
) -> Result<BlockDefinitionPayload, CodecError> {
    parse_state_record(
        source,
        version,
        "block definition state",
        "block definition",
        |cursor, header, state| {
            Ok(BlockDefinitionPayload {
                save_version_major: version,
                header,
                state,
                count_value: cursor.u32("block definition count value")?,
                entities: reference_list(cursor, 8, "block definition entity array")?,
                transform: cursor.reference("block definition transform reference")?,
                direction: cursor.reference("block definition direction reference")?,
                values: cursor.u32_array("block definition values")?,
                auxiliary: reference_list(cursor, 2, "block definition auxiliary list")?,
                instances: reference_list(cursor, 2, "block definition instance list")?,
                insertion: cursor.reference("block definition insertion point reference")?,
                guid: NativeBytes::new(cursor.array("block definition identifier")?),
                trailing: cursor.u32("block definition trailing value")?,
            })
        },
    )
}

type Raw<'a> = HashMap<(&'a str, u32), Option<&'a PmDcSketchEntity>>;

/// An instance whose definition curves are in its sketch.
pub(super) struct PlacedInstance<'a> {
    pub(super) record: &'a PmDcSketchEntity,
    pub(super) sketch: SketchId,
    pub(super) curves: &'a [&'a PmDcSketchEntity],
    /// Whether every definition curve is placed.
    pub(super) complete: bool,
}

/// The placed curve that each member link names.
pub(super) fn linked_curves<'a, 'e>(
    inventory: &'a SketchInventory,
    raw: &Raw<'a>,
    placed: &'e [Vec<ReadEntity>],
) -> HashMap<(&'a str, u32), &'e ReadEntity> {
    let placed = placed
        .iter()
        .flatten()
        .map(|entity| (&entity.id, entity))
        .collect::<HashMap<_, _>>();
    let curve_of = |link: &'a PmDcSketchEntity| {
        let PmDcSketchEntityKind::BlockMember { instances, member } = &link.kind else {
            return None;
        };
        let [instance] = instances.references() else {
            return None;
        };
        let token = link.identity.segment_token.as_str();
        let at = |reference: PmDcReference| *raw.get(&(token, reference.record_ordinal()?))?;
        let instance = at(*instance)?;
        if instance.sketch != link.sketch {
            return None;
        }
        placed
            .get(&block_curve_id(instance, at(*member)?)?)
            .copied()
    };
    inventory
        .entities
        .iter()
        .filter_map(|link| {
            let identity = &link.identity;
            Some((
                (identity.segment_token.as_str(), identity.record_ordinal),
                curve_of(link)?,
            ))
        })
        .collect()
}

/// The instances of the stated definitions, with their member links.
/// `projected` tells whether a relation of the sketch is a neutral relation.
pub(super) fn state_instances(
    inventory: &SketchInventory,
    placed: &[PlacedInstance<'_>],
    links: &HashMap<(&str, u32), &ReadEntity>,
    stated: &HashMap<(&str, u32), SketchId>,
    projected: impl Fn((&str, u32)) -> bool,
) -> Vec<ReadBlockInstance> {
    let mut out = Vec::new();
    let mut groups = HashMap::<_, Vec<_>>::new();
    let mut open_links = HashSet::new();
    for constraint in &inventory.constraints {
        let token = constraint.identity.segment_token.as_str();
        if let PmDcSketchConstraintKind::BlockGroup { members } = &constraint.kind {
            groups
                .entry((token, constraint.identity.record_ordinal))
                .or_default()
                .extend(members.references().iter().copied());
        } else if !projected((token, constraint.identity.record_ordinal)) {
            open_links.extend(
                super::operand_references(&constraint.kind)
                    .into_iter()
                    .filter_map(|(_, reference)| Some((token, reference.record_ordinal()?))),
            );
        }
    }
    let mut links_of = HashMap::<_, Vec<_>>::new();
    for link in &inventory.entities {
        if let PmDcSketchEntityKind::BlockMember { instances, .. } = &link.kind {
            for instance in instances.references() {
                links_of
                    .entry((link.identity.segment_token.as_str(), *instance))
                    .or_default()
                    .push(link);
            }
        }
    }
    for instance in placed {
        let token = instance.record.identity.segment_token.as_str();
        let ordinal = instance.record.identity.record_ordinal;
        let PmDcSketchEntityKind::BlockInstance {
            definition,
            group,
            placement,
            value,
            ..
        } = &instance.record.kind
        else {
            continue;
        };
        let (Some(id), Some(block), Some(placement), Some(group)) = (
            entity_id(instance.record),
            definition
                .record_ordinal()
                .and_then(|definition| stated.get(&(token, definition))),
            transform_mm(placement),
            group.record_ordinal(),
        ) else {
            continue;
        };
        let own = ordinal
            .checked_add(1)
            .and_then(|index| links_of.get(&(token, PmDcReference::new(index, true)?)))
            .map_or(&[][..], Vec::as_slice);
        let listed = groups
            .get(&(token, group))
            .into_iter()
            .flatten()
            .filter_map(|member| member.record_ordinal())
            .collect::<HashSet<_>>();
        let expected = own
            .iter()
            .map(|link| link.identity.record_ordinal)
            .chain([ordinal])
            .collect::<HashSet<_>>();
        if !instance.complete || *value != PLACED_VALUE || listed != expected {
            continue;
        }
        let placed = instance
            .curves
            .iter()
            .filter_map(|curve| Some((block_curve_id(instance.record, curve)?, entity_id(curve)?)))
            .collect::<BTreeMap<_, _>>();
        out.push(ReadBlockInstance {
            id,
            sketch: instance.sketch.clone(),
            block: block.clone(),
            placement,
            native_ref: instance.record.id(),
            placed,
            links: own
                .iter()
                .filter(|link| {
                    let key = (token, link.identity.record_ordinal);
                    links.contains_key(&key) && !open_links.contains(&key)
                })
                .map(|link| link.id())
                .collect(),
        });
    }
    out
}

fn transform_mm(placement: &[[FiniteReal; 3]; 3]) -> Option<Transform2> {
    let [first, second, _] = placement.map(|row| row.map(FiniteReal::get));
    Transform2::affine([first, second].map(|[u, v, offset]| [u, v, offset * MM_PER_CM]))
}

/// Gives each block its name and its folder. A block that not exactly one
/// folder lists is not stated, and neither are its instances.
pub(crate) fn attach_folders(
    projection: &mut SketchProjection,
    inventory: &SketchInventory,
    labels: &[PmDcFeatureLabel],
) {
    let folders = inventory
        .block_folders
        .iter()
        .map(|folder| (folder.segment_token.as_str(), folder.record_ordinal))
        .collect::<HashSet<_>>();
    let mut names = HashMap::new();
    let mut listed = HashMap::new();
    for label in labels {
        let token = label.identity.segment_token.as_str();
        let Some(owner) = label.header.owner.record_ordinal() else {
            continue;
        };
        insert_unique(&mut names, (token, owner), label);
        if folders.contains(&(token, owner)) {
            for member in label.participants.references() {
                if let Some(member) = member.record_ordinal() {
                    insert_unique(&mut listed, (token, member), label);
                }
            }
        }
    }
    let name = |owner: (&str, u32)| (*names.get(&owner)?)?.name().map(str::to_owned);
    let mut unlisted = HashSet::new();
    projection.reads.blocks.retain_mut(|block| {
        let key = (
            block.record.segment_token.as_str(),
            block.record.record_ordinal,
        );
        let Some(Some(label)) = listed.get(&key) else {
            unlisted.insert(block.id.clone());
            return false;
        };
        block.name = name(key);
        let Some(folder) = label.header.owner.index().checked_sub(1) else {
            unlisted.insert(block.id.clone());
            return false;
        };
        block.folder = Some(BlockFolder {
            key: format!("{}-{folder}", key.0),
            name: label.name().map(str::to_owned),
        });
        true
    });
    let (stated, dropped) = std::mem::take(&mut projection.reads.block_instances)
        .into_iter()
        .partition(|instance: &ReadBlockInstance| !unlisted.contains(&instance.block));
    projection.reads.block_instances = stated;
    for instance in dropped {
        projection.stated_records.remove(&instance.native_ref);
        for link in &instance.links {
            projection.stated_records.remove(link);
        }
    }
}
