// SPDX-License-Identifier: Apache-2.0
//! The result that each transferred body is (`catia.md` §7.7, Bodies).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::hex_number;
use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::topology::Face;

use crate::naming_report::NamingReport;
use crate::native::feature_tree::part_root;
use crate::native::named_records::NamedRecords;
use crate::native::CatiaNative;
use crate::surfacic_mesh::e5_face_record_id;

// resource-cap: MAX_TAG_READS_PER_LISTED_ITEM = 4
const MAX_TAG_READS_PER_LISTED_ITEM: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Producer {
    pub(crate) entity: u32,
    pub(crate) owner: Option<u32>,
}

pub(crate) fn read(
    reports: &[NamingReport],
    named: &NamedRecords<'_>,
    native: &CatiaNative,
    geometry: &Topology,
) -> (Vec<Option<Producer>>, bool) {
    let (entities, bounded) = results(reports, &body_tags(geometry));
    let root = part_root(native.feature_containers.iter());
    let (Some(root), true) = (root, entities.iter().any(Option::is_some)) else {
        return (vec![None; entities.len()], bounded);
    };
    let producers = entities
        .into_iter()
        .map(|entity| {
            let record = named.record(&root.object_graph, entity?)?;
            Some(Producer {
                entity: entity?,
                owner: record.object.owner_entity_id(),
            })
        })
        .collect();
    (producers, bounded)
}

fn results(reports: &[NamingReport], bodies: &[HashSet<u32>]) -> (Vec<Option<u32>>, bool) {
    let holders = bodies
        .iter()
        .enumerate()
        .flat_map(|(body, tags)| tags.iter().map(move |tag| (*tag, body)))
        .collect::<HashMap<_, _>>();
    let mut found = vec![None; bodies.len()];
    if holders.is_empty() {
        return (found, false);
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
        return (found, true);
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
                return (found, true);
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
            let count = counts.entry(body).or_default();
            let Some(next) = count.checked_add(1) else {
                return (found, true);
            };
            *count = next;
        }
        for (body, count) in counts {
            if count == bodies[body].len() && found[body].is_none() {
                found[body] = Some(result.entity);
                let Some(remaining) = left.checked_sub(1) else {
                    return (found, true);
                };
                left = remaining;
            }
        }
    }
    (found, false)
}

fn body_tags(geometry: &Topology) -> Vec<HashSet<u32>> {
    let bodies = geometry
        .bodies
        .iter()
        .enumerate()
        .map(|(at, body)| (&body.id, at))
        .collect::<HashMap<_, _>>();
    let owners = geometry.body_owners();
    let mut tags = vec![HashSet::new(); geometry.bodies.len()];
    let mut holders = HashMap::new();
    let mut unread = HashSet::new();
    for (face, tag) in face_tags(geometry) {
        let Some(&body) = owners.of_face(face).and_then(|body| bodies.get(body)) else {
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

pub(super) fn face_tags(geometry: &Topology) -> impl Iterator<Item = (&Face, Option<u32>)> {
    let records = TopologyRecords::new(geometry);
    geometry.faces.iter().map(move |face| {
        (
            face,
            face_tag(face, records.surfaces(face.surface.as_str())),
        )
    })
}

fn face_tag(face: &Face, surface: Option<&Surface>) -> Option<u32> {
    if let Some(record) = e5_face_record_id(face) {
        return Some(record);
    }
    let source = surface?.source_object.as_ref()?.object_id.as_str();
    let tag = ["cgm-carrier:", "cgm-face:"]
        .into_iter()
        .find_map(|kind| source.strip_prefix(kind))?;
    hex_number(tag.as_bytes()).and_then(|number| u32::try_from(number).ok())
}

#[cfg(test)]
mod tests;
