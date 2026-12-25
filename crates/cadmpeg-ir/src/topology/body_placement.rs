// SPDX-License-Identifier: Apache-2.0
//! Bodies whose placements a codec states in their geometry (§3.4).
//!
//! A record that bodies under different placements share has one image for each
//! of them, so each body needs a copy of its own before the records move.

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::body_reach::{BodyIndex, UsedRecord};
use super::Body;
use crate::document::Topology;
use crate::ids::BodyId;
use crate::index::FastBuildHasher;
use crate::scalar::PositiveLength;
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use crate::transform::Transform;

type Ids<T> = HashMap<String, T, FastBuildHasher>;

/// A coedge, loop, face, shell or region that two bodies use and that needs a
/// different content for each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedRecord {
    /// The word for a record of this kind.
    pub kind: &'static str,
    /// The identity of the record.
    pub id: String,
    /// A body that uses the record, under another placement than its first
    /// user.
    pub body: BodyId,
}

/// The copies that give each body its own points, surfaces, parameter-space
/// curves, curves, vertices and edges, where bodies under different placements
/// share them.
#[derive(Debug)]
pub struct BodyCopies {
    /// For each body with copies: the identity of the copy of each record.
    bodies: Vec<Ids<String>>,
    /// The bodies, by their positions in `bodies`, that copy each record.
    copied: Ids<Vec<usize>>,
    /// The body that uses each record first, where that record names a copy.
    moved: Ids<usize>,
}

impl BodyCopies {
    /// Plans the copies for the bodies of `geometry` under the placements that
    /// `placement` gives. `None` where no body needs a copy.
    ///
    /// The first body that uses a record keeps it. Another body copies a
    /// record that its first user has under a different placement, and a
    /// record that names such a copy. The identity of a copy starts with
    /// `prefix` and names the record and the body.
    ///
    /// # Errors
    ///
    /// Names the first record that would need a copy and is a coedge, a loop, a
    /// face, a shell or a region.
    pub fn plan(
        geometry: &Topology,
        prefix: &str,
        placement: impl Fn(&Body) -> Option<Transform>,
    ) -> Result<Option<Self>, SharedRecord> {
        let placements: Vec<_> = geometry.bodies.iter().map(placement).collect();
        if placements.windows(2).all(|pair| pair[0] == pair[1]) {
            return Ok(None);
        }
        let index = BodyIndex::new(geometry);
        let mut first = HashMap::<UsedRecord<'_>, usize, FastBuildHasher>::default();
        let mut shared = HashSet::<UsedRecord<'_>, FastBuildHasher>::default();
        let mut used = Vec::with_capacity(geometry.bodies.len());
        for (position, body) in geometry.bodies.iter().enumerate() {
            let mut records = BTreeSet::new();
            index.walk(UsedRecord::Body(&body.id), |record| records.insert(record));
            for &record in &records {
                match first.entry(record) {
                    Entry::Vacant(entry) => {
                        entry.insert(position);
                    }
                    Entry::Occupied(_) => {
                        shared.insert(record);
                    }
                }
            }
            used.push(records);
        }
        let mut plan = Self {
            bodies: Vec::new(),
            copied: Ids::default(),
            moved: Ids::default(),
        };
        for (position, (body, records)) in geometry.bodies.iter().zip(&used).enumerate() {
            let mut copies = Ids::default();
            let names_a_copy = |record, copies: &Ids<String>| {
                let mut found = false;
                index.names(record, |named| found |= copies.contains_key(named.as_str()));
                found
            };
            // The records come after the ones that they name, other than a
            // composite curve, which can name a curve after it.
            loop {
                let before = copies.len();
                for &record in records {
                    let owner = first.get(&record).copied().unwrap_or(position);
                    if owner == position
                        || !has_copies(record)
                        || copies.contains_key(record.as_str())
                    {
                        continue;
                    }
                    if placements[owner] != placements[position] || names_a_copy(record, &copies) {
                        let copy = format!(
                            "{prefix}:{}#{}@{}",
                            record.kind(),
                            record.as_str().replace('#', "/"),
                            body.id.as_str().replace('#', "/")
                        );
                        copies.insert(record.as_str().to_owned(), copy);
                    }
                }
                if copies.len() == before {
                    break;
                }
            }
            if copies.is_empty() {
                continue;
            }
            let at = plan.bodies.len();
            for &record in records {
                if copies.contains_key(record.as_str()) {
                    plan.copied
                        .entry(record.as_str().to_owned())
                        .or_default()
                        .push(at);
                } else if names_a_copy(record, &copies) {
                    if shared.contains(&record) && !has_copies(record) {
                        return Err(SharedRecord {
                            kind: record.kind(),
                            id: record.as_str().to_owned(),
                            body: body.id.clone(),
                        });
                    }
                    plan.moved.insert(record.as_str().to_owned(), at);
                }
            }
            plan.bodies.push(copies);
        }
        Ok((!plan.bodies.is_empty()).then_some(plan))
    }

    /// Adds the copies to `geometry`, the geometry of [`Self::plan`], after
    /// the records of their arenas, and moves the references of each body to
    /// its copies. The radial ring of an edge that has copies holds the
    /// coedges of one copy, in the order of the ring.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the reference walk.
    pub fn make(self, ctx: &DecodeContext<'_>, geometry: &mut Topology) -> Result<(), CodecError> {
        let rings = (geometry.coedges.iter().enumerate())
            .filter(|(_, coedge)| self.copied.contains_key(coedge.edge.as_str()))
            .map(|(position, _)| position)
            .collect::<Vec<_>>();
        let mut maps: Vec<_> = self
            .bodies
            .iter()
            .map(|copies| {
                IdentityMap::new(|id| Ok(copies.get(id).map_or(id, String::as_str).to_owned()))
            })
            .collect();
        macro_rules! copy_and_move {
            ($($arena:ident),*) => {$(
                let mut copies = Vec::new();
                for record in &mut geometry.$arena {
                    for &body in self.copied.get(record.id.as_str()).into_iter().flatten() {
                        copies.push((body, record.clone().rewrite_identities(ctx, &mut maps[body])?));
                    }
                    if let Some(&body) = self.moved.get(record.id.as_str()) {
                        *record = record.clone().rewrite_identities(ctx, &mut maps[body])?;
                    }
                }
                copies.sort_by_key(|(body, _)| *body);
                geometry.$arena.extend(copies.into_iter().map(|(_, record)| record));
            )*};
        }
        copy_and_move!(
            points, surfaces, pcurves, curves, vertices, edges, coedges, loops, faces, shells,
            regions
        );
        close_rings(geometry, &rings);
        Ok(())
    }
}

/// Whether a body can have its own copy of `record`. A coedge, a loop, a face,
/// a shell and a region name the record above them, so another body cannot use
/// a copy of one.
const fn has_copies(record: UsedRecord<'_>) -> bool {
    matches!(
        record,
        UsedRecord::Point(_)
            | UsedRecord::Surface(_)
            | UsedRecord::Pcurve(_)
            | UsedRecord::Curve(_)
            | UsedRecord::Vertex(_)
            | UsedRecord::Edge(_)
    )
}

/// Links each coedge at `positions` to the next coedge of its radial ring that
/// is on the same edge.
fn close_rings(geometry: &mut Topology, positions: &[usize]) {
    let coedges = &geometry.coedges;
    let by_id: HashMap<&str, usize, FastBuildHasher> = (positions.iter())
        .map(|&position| (coedges[position].id.as_str(), position))
        .collect();
    let next = |position: usize| by_id.get(coedges[position].radial_next.as_str()).copied();
    let links: Vec<_> = positions
        .iter()
        .filter_map(|&start| {
            let mut at = next(start)?;
            for _ in 0..positions.len() {
                if at == start || coedges[at].edge == coedges[start].edge {
                    return Some((start, coedges[at].id.clone()));
                }
                at = next(at)?;
            }
            None
        })
        .collect();
    for (position, next) in links {
        geometry.coedges[position].radial_next = next;
    }
}

/// For each record that a placed body uses, the placement that it moves under
/// and the body. Bodies under different placements must not share a record that
/// moves ([`BodyCopies`]).
#[must_use]
pub fn placed_records(
    geometry: &Topology,
    placement: impl Fn(&Body) -> Option<Transform>,
) -> HashMap<&str, (Transform, &BodyId), FastBuildHasher> {
    let mut placed = HashMap::default();
    let mut index = None;
    for body in &geometry.bodies {
        let Some(transform) = placement(body) else {
            continue;
        };
        index.get_or_insert_with(|| BodyIndex::new(geometry)).walk(
            UsedRecord::Body(&body.id),
            |record| {
                placed
                    .insert(record.as_str(), (transform, &body.id))
                    .is_none_or(|(_, other)| *other != body.id)
            },
        );
    }
    placed
}

/// Multiplies the tolerance of each edge, vertex and face of `geometry` by the
/// greatest factor by which the transform that `placement` gives for its
/// identity stretches a length ([`Transform::largest_stretch`]).
///
/// Returns the identities of the records whose tolerance leaves the finite
/// range; each of them then states no tolerance.
#[must_use]
pub fn stretch_tolerances(
    geometry: &mut Topology,
    placement: impl Fn(&str) -> Option<Transform>,
) -> Vec<String> {
    let mut lost = Vec::new();
    let mut last = None;
    let mut stretch = |id: &str, tolerance: &mut Option<PositiveLength>| {
        let (Some(value), Some(transform)) = (*tolerance, placement(id)) else {
            return;
        };
        let factor = match last {
            Some((known, factor)) if known == transform => factor,
            _ => transform.largest_stretch(),
        };
        last = Some((transform, factor));
        *tolerance = PositiveLength::new(value.get() * factor);
        if tolerance.is_none() {
            lost.push(id.to_owned());
        }
    };
    for edge in &mut geometry.edges {
        stretch(edge.id.as_str(), &mut edge.tolerance);
    }
    for vertex in &mut geometry.vertices {
        stretch(vertex.id.as_str(), &mut vertex.tolerance);
    }
    for face in &mut geometry.faces {
        stretch(face.id.as_str(), &mut face.tolerance);
    }
    lost
}

#[cfg(test)]
mod tests;
