// SPDX-License-Identifier: Apache-2.0
//! The result that each transferred body is (`catia.md` §7.7, Bodies).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::topology::Face;

use crate::naming_report::NamingReport;
use crate::native::feature_tree::part_root;
use crate::native::named_records::NamedRecords;
use crate::native::CatiaNative;
use crate::surfacic_mesh::e5_face_record_id;

/// The most tags that the reader reads for each member that a result lists and
/// for each tag that a member has. A member can have any number of tags, and
/// any number of results can list it.
// resource-cap: MAX_TAG_READS_PER_LISTED_ITEM = 4
const MAX_TAG_READS_PER_LISTED_ITEM: usize = 16;

/// The record of a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Producer {
    pub(crate) entity: u32,
    /// The entity that owns the record: the feature of a result with a record
    /// of its own.
    pub(crate) owner: Option<u32>,
}

/// The producer of each body of `geometry`, in body order.
pub(crate) fn read(
    reports: &[NamingReport],
    named: &NamedRecords<'_>,
    native: &CatiaNative,
    geometry: &Topology,
) -> Vec<Option<Producer>> {
    let entities = results(reports, &body_tags(geometry));
    let root = part_root(native.feature_containers.iter());
    let (Some(root), true) = (root, entities.iter().any(Option::is_some)) else {
        return vec![None; entities.len()];
    };
    entities
        .into_iter()
        .map(|entity| {
            let record = named.record(&root.object_graph, entity?)?;
            Some(Producer {
                entity: entity?,
                owner: record.object.owner_entity_id(),
            })
        })
        .collect()
}

/// The entity of the last result that lists every tag of each body. A body
/// without tags has none.
fn results(reports: &[NamingReport], bodies: &[HashSet<u32>]) -> Vec<Option<u32>> {
    let holders = bodies
        .iter()
        .enumerate()
        .flat_map(|(body, tags)| tags.iter().map(move |tag| (*tag, body)))
        .collect::<HashMap<_, _>>();
    let mut found = vec![None; bodies.len()];
    if holders.is_empty() {
        return found;
    }
    let listed = |report: &NamingReport| {
        let members = report.results.iter().map(|result| result.members.len());
        let tags = report.members.values().map(|member| member.tags.len());
        members.chain(tags).sum::<usize>()
    };
    let limit = reports
        .iter()
        .map(listed)
        .sum::<usize>()
        .checked_mul(MAX_TAG_READS_PER_LISTED_ITEM);
    let Some(work) = limit.map(WorkBudget::new) else {
        return found;
    };
    let mut left = bodies.iter().filter(|tags| !tags.is_empty()).count();
    let results = reports
        .iter()
        .rev()
        .flat_map(|report| report.results.iter().rev().map(move |it| (report, it)));
    for (report, result) in results {
        if left == 0 {
            break;
        }
        let mut read = HashSet::new();
        let mut listed = HashSet::new();
        for id in &result.members {
            let Some(member) = report.members.get(id).filter(|_| read.insert(*id)) else {
                continue;
            };
            if !work.charge_by(member.tags.len()) {
                return found;
            }
            listed.extend(
                member
                    .tags
                    .iter()
                    .filter_map(|tag| Some((*tag, *holders.get(tag)?))),
            );
        }
        let mut counts = HashMap::<_, usize>::new();
        for (_, body) in listed {
            *counts.entry(body).or_default() += 1;
        }
        for (body, count) in counts {
            if count == bodies[body].len() && found[body].is_none() {
                found[body] = Some(result.entity);
                left -= 1;
            }
        }
    }
    found
}

/// The face tags of each body, in body order. A body with a face without a tag
/// or with a tag of another body has none.
fn body_tags(geometry: &Topology) -> Vec<HashSet<u32>> {
    let bodies = geometry
        .bodies
        .iter()
        .enumerate()
        .map(|(at, body)| (&body.id, at))
        .collect::<HashMap<_, _>>();
    let regions = geometry
        .regions
        .iter()
        .filter_map(|region| Some((&region.id, *bodies.get(&region.body)?)))
        .collect::<HashMap<_, _>>();
    let shells = geometry
        .shells
        .iter()
        .filter_map(|shell| Some((&shell.id, *regions.get(&shell.region)?)))
        .collect::<HashMap<_, _>>();
    let mut tags = vec![HashSet::new(); geometry.bodies.len()];
    let mut holders = HashMap::new();
    let mut unread = HashSet::new();
    for (face, tag) in face_tags(geometry) {
        let Some(&body) = shells.get(&face.shell) else {
            continue;
        };
        let Some(tag) = tag else {
            unread.insert(body);
            continue;
        };
        let holder = *holders.entry(tag).or_insert(body);
        if holder != body {
            unread.extend([holder, body]);
        }
        tags[body].insert(tag);
    }
    for body in unread {
        tags[body].clear();
    }
    tags
}

/// Each face with its kernel tag.
pub(super) fn face_tags(geometry: &Topology) -> impl Iterator<Item = (&Face, Option<u32>)> {
    let surfaces = geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, surface))
        .collect::<HashMap<_, _>>();
    geometry
        .faces
        .iter()
        .map(move |face| (face, face_tag(face, surfaces.get(&face.surface).copied())))
}

/// The kernel tag of a face: the tag of its carrier or its own, or the identity
/// of its record in an object stream.
fn face_tag(face: &Face, surface: Option<&Surface>) -> Option<u32> {
    if let Some(record) = e5_face_record_id(face) {
        return Some(record);
    }
    let source = surface?.source_object.as_ref()?.object_id.as_str();
    let tag = ["cgm-carrier:", "cgm-face:"]
        .into_iter()
        .find_map(|kind| source.strip_prefix(kind))?;
    u32::from_str_radix(tag, 16).ok()
}

#[cfg(test)]
mod tests;
