// SPDX-License-Identifier: Apache-2.0
//! The rules that the persistent links and tags of one document keep.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::document::Topology;

use super::{PersistentDesignLink, PersistentSubentityTag};

/// A rule that persistent links or tags break, with the ids of the records.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LinkFault<'a> {
    /// The record names no entity of the model that its kind can name.
    Target(&'a str),
    /// The groups of one owner do not have the numbers 0, 1, 2 in turn.
    Ordinals(Vec<&'a str>),
}

/// The faults of the persistent links of the bodies of `geometry`.
pub(crate) fn design_link_faults<'a>(
    geometry: &Topology,
    links: &'a [PersistentDesignLink],
) -> Vec<LinkFault<'a>> {
    let bodies = geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    group_faults(links.iter().map(|link| {
        let held = matches!(&link.target, AttributeTarget::Body(id) if bodies.contains(id));
        (link.id.as_str(), held.then_some(&link.target), link.ordinal)
    }))
}

/// The faults of the tag groups of the faces and edges of `geometry`. A group
/// on a body outside the current model can name an entity that is not there.
pub(crate) fn subentity_tag_faults<'a>(
    geometry: &Topology,
    tags: &'a [PersistentSubentityTag],
) -> Vec<LinkFault<'a>> {
    let faces = geometry
        .faces
        .iter()
        .map(|face| &face.id)
        .collect::<HashSet<_>>();
    let edges = geometry
        .edges
        .iter()
        .map(|edge| &edge.id)
        .collect::<HashSet<_>>();
    group_faults(tags.iter().filter_map(|tag| {
        let held = match &tag.target {
            AttributeTarget::Face(id) => Some(faces.contains(id)),
            AttributeTarget::Edge(id) => Some(edges.contains(id)),
            _ => None,
        };
        if tag.is_past() && held == Some(false) {
            return None;
        }
        // A target can carry several tag attributes, and each numbers its own
        // groups.
        Some((
            tag.id.as_str(),
            (held == Some(true)).then_some((&tag.target, tag.attribute_id())),
            tag.ordinal,
        ))
    }))
}

fn group_faults<'a, K: Ord>(
    records: impl Iterator<Item = (&'a str, Option<K>, u32)>,
) -> Vec<LinkFault<'a>> {
    let mut faults = Vec::new();
    let mut groups = BTreeMap::<K, Vec<(u32, &str)>>::new();
    for (id, owner, ordinal) in records {
        match owner {
            Some(owner) => groups.entry(owner).or_default().push((ordinal, id)),
            None => faults.push(LinkFault::Target(id)),
        }
    }
    for mut group in groups.into_values() {
        group.sort_by_key(|(ordinal, _)| *ordinal);
        if group
            .iter()
            .enumerate()
            .any(|(at, (ordinal, _))| index_from_u32(*ordinal) != at)
        {
            faults.push(LinkFault::Ordinals(
                group.into_iter().map(|(_, id)| id).collect(),
            ));
        }
    }
    faults
}
