// SPDX-License-Identifier: Apache-2.0
//! The passes that fit the listed faces of one group, each on what the passes
//! before it found.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::collections::insert_agreeing;
use std::collections::{btree_map::Entry, BTreeMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;

use super::super::roster::Member;
use super::super::transfer::MAX_CORROBORATED_VERTEX_GAP_MM;
use super::super::trimmed_face::{DecodedFace, Source};
use super::super::{Patch, SheetSurfaceFit, Use, GAP_MM};
use super::endpoint_sites::EndpointSites;
use super::witnesses::{self, PrimarySites};
use crate::nurbs::LaneRefusals;
use crate::wire::bytes::AllocationReference;

// resource-cap: MAX_VERTEX_RETRIES = 4
const MAX_VERTEX_RETRIES: usize = 3;
pub(super) const ANCHOR_AGREEMENT_MM: f64 = 0.0004;
pub(in super::super) const VERTEX_RETRY_PRIORITY: u8 = 5;
pub(in super::super) const ROLLING_BOUNDARY_RETRY_PRIORITY: u8 = u8::MAX;
pub(super) const DISPUTED_VERTEX_PENALTY: u8 = 16;

pub(super) type Sites = BTreeMap<(usize, usize), BTreeMap<usize, Option<Point3>>>;

pub(super) fn add_site(sites: &mut Sites, body: (usize, usize), id: usize, point: Point3) {
    keep_agreeing_point(sites.entry(body).or_default(), id, point);
}

/// A face in one of the shells that name it.
type FaceKey = ((usize, usize), usize);

pub(super) struct FacePasses<'a, R, P> {
    ir: &'a CadIr,
    source: &'a Source<'a, R, P>,
    carriers: &'a BTreeMap<usize, usize>,
    listed: BTreeMap<FaceKey, (usize, Member)>,
    decoded: BTreeMap<FaceKey, DecodedFace<'a>>,
    /// The decoded faces that no vertex pass has given a patch.
    pending: Vec<FaceKey>,
    primary: PrimarySites,
    endpoints: EndpointSites,
    patches: Vec<Patch>,
}

impl<'a, R, P> FacePasses<'a, R, P>
where
    R: Fn(usize, AllocationReference) -> Option<usize>,
    P: Fn(usize) -> Option<usize>,
{
    pub(super) fn new(
        ir: &'a CadIr,
        source: &'a Source<'a, R, P>,
        carriers: &'a BTreeMap<usize, usize>,
    ) -> Self {
        Self {
            ir,
            source,
            carriers,
            listed: BTreeMap::new(),
            decoded: BTreeMap::new(),
            pending: Vec::new(),
            primary: PrimarySites::default(),
            endpoints: EndpointSites::default(),
            patches: Vec::new(),
        }
    }

    /// Fits a listed face by itself. `rectangle` is its patch where its four
    /// sides are the limits of its carrier.
    pub(super) fn read_face(
        &mut self,
        index: usize,
        position: usize,
        member: Member,
        rectangle: Option<Patch>,
        refusal: &mut LaneRefusals,
    ) {
        let key = (member.body, position);
        self.listed.insert(key, (index, member));
        if let Some(patch) = rectangle {
            self.patches.push(patch);
            return;
        }
        let decoded = self
            .source
            .decode(self.ir, index, member, self.carriers, refusal);
        let Some(decoded) = decoded else {
            return;
        };
        for site @ (vertex, _, point, explicit, _) in decoded.endpoint_sites() {
            if explicit {
                let points = std::iter::once((vertex, point));
                self.primary.record(member.body, position, points);
            }
            self.endpoints.record(member.body, position, site);
        }
        if let Some(patch) = decoded.patch(None) {
            self.patches.push(patch);
        } else {
            self.pending.push(key);
        }
        self.decoded.insert(key, decoded);
    }

    /// The patches of the group after all passes.
    pub(super) fn run(mut self, refusal: &mut LaneRefusals) -> Result<Vec<Patch>, CodecError> {
        self.retry_on_shared_vertices();
        self.recover_on_shell_edges(refusal);
        self.refit_on_disputed_vertices(refusal)?;
        self.recover_rolling_boundaries();
        self.retry_on_witnesses();
        if !self.pending.is_empty() {
            self.retry_pending(&self.endpoints.native_sites());
        }
        let endpoints = std::mem::take(&mut self.endpoints);
        endpoints.resolve(&mut self.patches);
        self.refit_rolling_on_neighbors(refusal);
        for patch in &mut self.patches {
            if patch.recovery.endpoint_vertex_shift > GAP_MM
                && matches!(patch.surface_fit, Some(SheetSurfaceFit::RollingBall { .. }))
            {
                if let Some(surface) = self
                    .decoded
                    .get(&(patch.body, patch.face))
                    .and_then(|face| face.extended_corner_surface(patch))
                {
                    patch.surface = surface;
                }
            }
        }
        for key in self.pending {
            if self
                .decoded
                .get(&key)
                .is_some_and(DecodedFace::take_alternate_lines_bounded)
            {
                refusal.push_sheet_patch_search_bounded(
                    "alternate line choice",
                    super::super::trimmed_face::MAX_ALTERNATE_LINES,
                    "choices",
                );
            }
        }
        Ok(self.patches)
    }

    /// The decoded face of `key`, read here when no pass kept it.
    fn face(&mut self, key: FaceKey, refusal: &mut LaneRefusals) -> Option<&DecodedFace<'a>> {
        match self.decoded.entry(key) {
            Entry::Occupied(place) => Some(place.into_mut()),
            Entry::Vacant(place) => {
                let &(index, member) = self.listed.get(&key)?;
                let face = self
                    .source
                    .decode(self.ir, index, member, self.carriers, refusal)?;
                Some(place.insert(face))
            }
        }
    }

    /// Fits the pending faces on the vertices that the patches of their shell
    /// agree on, until a round finds no further patch.
    fn retry_on_shared_vertices(&mut self) {
        for _ in 0..MAX_VERTEX_RETRIES {
            if self.pending.is_empty() {
                break;
            }
            let mut sites = Sites::new();
            for patch in &self.patches {
                for side in &patch.sides {
                    for (id, point) in side.vertices {
                        add_site(&mut sites, patch.body, id, point);
                    }
                }
            }
            if !self.retry_pending(&agreed(sites)) {
                break;
            }
        }
    }

    /// Fits the pending faces again on `known` vertices and keeps the faces
    /// that still have no patch. Whether a face got one.
    fn retry_pending(&mut self, known: &KnownVertices) -> bool {
        let before = self.patches.len();
        let (decoded, patches) = (&mut self.decoded, &mut self.patches);
        self.pending.retain(|key| {
            let patch = decoded.get_mut(key).and_then(|face| {
                let vertices = known.get(&face.member.body)?;
                face.retry(vertices)
            });
            let Some(mut patch) = patch else {
                return true;
            };
            patch.priority = VERTEX_RETRY_PRIORITY;
            patches.push(patch);
            false
        });
        self.patches.len() != before
    }

    /// Gives a pending face the boundary that its neighbors have.
    fn recover_on_shell_edges(&mut self, refusal: &mut LaneRefusals) {
        if self.pending.is_empty() {
            return;
        }
        let mut edges = BTreeMap::<_, BTreeMap<_, _>>::new();
        for patch in &self.patches {
            let by_edge = edges.entry(patch.body).or_default();
            for side in &patch.sides {
                by_edge.entry(side.edge).or_insert(side);
            }
        }
        let recovered = self
            .pending
            .iter()
            .filter_map(|key| {
                let face = &self.decoded[key];
                face.recover_from_shell_edges(edges.get(&face.member.body)?, refusal)
            })
            .collect::<Vec<_>>();
        self.patches.extend(recovered);
    }

    /// The positions of the vertices on which patches differ, from the most
    /// patches, the stated sites, and last the paired stations.
    fn disputed_vertices(&mut self) -> KnownVertices {
        let mut disputed = witnesses::disputed(&self.patches);
        std::mem::take(&mut self.primary).corroborate(&mut disputed);
        let mut paired_stations = BTreeMap::<_, Option<Point3>>::new();
        for patch in &self.patches {
            let Some((vertex, point)) = patch.recovery.paired_station_vertex else {
                continue;
            };
            insert_agreeing(
                &mut paired_stations,
                (patch.body, vertex),
                point,
                |prior, next| prior.distance(*next) <= GAP_MM,
            );
        }
        for ((body, vertex), point) in paired_stations {
            if let Some(point) = point {
                let known = disputed.entry(body).or_default();
                known.entry(vertex).or_insert(point);
            }
        }
        disputed
    }

    /// Fits each patch that misses a disputed vertex again on it, or puts the
    /// patch behind the others where that fails.
    fn refit_on_disputed_vertices(&mut self, refusal: &mut LaneRefusals) -> Result<(), CodecError> {
        let mut disputed = self.disputed_vertices();
        self.endpoints.split_sites(&mut disputed);
        let boundary_sites = self.endpoints.boundary_refit_sites(&self.patches);
        if disputed.is_empty() && boundary_sites.is_empty() {
            return Ok(());
        }
        let patches = std::mem::take(&mut self.patches);
        let edges = uses_by_edge(&patches);
        let mut replacements = Vec::new();
        for (index, patch) in patches.iter().enumerate() {
            let combined;
            let sites = match (disputed.get(&patch.body), boundary_sites.get(&patch.face)) {
                (Some(common), Some(boundary)) => {
                    combined = common
                        .iter()
                        .chain(boundary)
                        .map(|(&vertex, &point)| (vertex, point))
                        .collect();
                    &combined
                }
                (Some(sites), None) | (None, Some(sites)) => sites,
                (None, None) => continue,
            };
            if !witnesses::disagrees(patch, sites) {
                continue;
            }
            let recovered = self
                .face((patch.body, patch.face), refusal)
                .and_then(|face| {
                    face.patch(Some(sites))
                        .filter(|refitted| !witnesses::disagrees(refitted, sites))
                        .or_else(|| face.recover_rolling_boundary(Some(sites)))
                })
                .filter(|refitted| !witnesses::disagrees(refitted, sites))
                .or_else(|| witnesses::repair_boundary(patch, sites, edges.get(&patch.body)?));
            replacements.push((index, recovered));
        }
        self.patches = patches;
        for (index, replacement) in replacements {
            let patch = &mut self.patches[index];
            if let Some(mut refitted) = replacement {
                refitted.priority = patch.priority;
                *patch = refitted;
            } else {
                patch.priority = patch
                    .priority
                    .checked_add(DISPUTED_VERTEX_PENALTY)
                    .ok_or_else(|| CodecError::malformed("CATIA patch priority overflow"))?;
            }
        }
        Ok(())
    }

    /// Adds a patch whose rolling ball reaches past its limits for each face
    /// that is still pending.
    fn recover_rolling_boundaries(&mut self) {
        let recovered = self
            .pending
            .iter()
            .filter_map(|key| self.decoded[key].recover_rolling_boundary(None));
        self.patches.extend(recovered);
    }

    fn retry_on_witnesses(&mut self) {
        if !self.pending.is_empty() {
            let sites = witnesses::retry_sites(&self.patches);
            self.retry_pending(&sites);
        }
    }

    /// Adds a second patch on the edges of its neighbors for each rolling ball
    /// whose vertices lie apart from theirs.
    fn refit_rolling_on_neighbors(&mut self, refusal: &mut LaneRefusals) {
        let patches = std::mem::take(&mut self.patches);
        let uses = uses_by_edge(&patches);
        let refits = patches
            .iter()
            .filter_map(|patch| {
                let edges = edges_of_apart_neighbors(patch, uses.get(&patch.body)?)?;
                let face = self.face((patch.body, patch.face), refusal)?;
                let mut refit = face.recover_from_shell_edges(&edges, refusal)?;
                refit.priority = ROLLING_BOUNDARY_RETRY_PRIORITY;
                Some(refit)
            })
            .collect::<Vec<_>>();
        let mut alternates = Vec::new();
        for patch in &patches {
            if !matches!(patch.surface_fit, Some(SheetSurfaceFit::RollingBall { .. }))
                || !patch.inner_starts.is_empty()
            {
                continue;
            }
            let peers = &uses[&patch.body];
            if patch.recovery.endpoint_vertex_shift == 0.0
                && !patch.sides.iter().any(|s| {
                    peers[&s.edge].iter().any(|(f, other)| {
                        *f != patch.face
                            && s.vertices.iter().any(|(v, p)| {
                                other
                                    .vertices
                                    .iter()
                                    .any(|(id, q)| id == v && p.distance(*q) > GAP_MM)
                            })
                    })
                })
            {
                continue;
            }
            let Some(face) = self.face((patch.body, patch.face), refusal) else {
                continue;
            };
            let Some(surface) = face.full_rolling_surface() else {
                continue;
            };
            let mut next = patch.clone();
            next.surface = surface;
            for side in &mut next.sides {
                let Some(accuracy) = &mut side.inferred_accuracy else {
                    continue;
                };
                if accuracy.bound_mm <= GAP_MM {
                    continue;
                }
                let mut stations = BTreeMap::new();
                for (other, _) in &peers[&side.edge] {
                    if *other == patch.face {
                        continue;
                    }
                    let Some(peer) = self.face((patch.body, *other), refusal) else {
                        continue;
                    };
                    for (v, e, pt, _, _) in peer.endpoint_sites() {
                        if e == side.edge {
                            keep_agreeing_point(&mut stations, v, pt);
                        }
                    }
                }
                accuracy.stations = side
                    .vertices
                    .map(|(id, _)| stations.get(&id).copied().flatten());
            }
            next.recovery.full_rolling_retry = true;
            alternates.push(next);
        }
        self.patches = patches;
        self.patches.extend(refits);
        self.patches.extend(alternates);
    }
}

/// The uses of the edges of a rolling-ball patch by its neighbors, where each
/// edge has one neighbor and a vertex of one lies apart from the patch.
fn edges_of_apart_neighbors<'p>(
    patch: &Patch,
    uses: &EdgeUses<'p>,
) -> Option<BTreeMap<usize, &'p Use>> {
    if !matches!(patch.surface_fit, Some(SheetSurfaceFit::RollingBall { .. })) {
        return None;
    }
    let mut peers = BTreeMap::new();
    let mut apart = false;
    for side in &patch.sides {
        let mut others = uses
            .get(&side.edge)?
            .iter()
            .filter(|(face, _)| *face != patch.face);
        let (_, peer) = *others.next()?;
        if others.next().is_some() {
            return None;
        }
        apart |= side.vertices.iter().any(|(id, point)| {
            peer.vertices.iter().any(|(other, anchor)| {
                id == other && point.distance(*anchor) > MAX_CORROBORATED_VERTEX_GAP_MM
            })
        });
        peers.insert(side.edge, peer);
    }
    apart.then_some(peers)
}

/// The first of `points`, when every other one lies within `limit` of it.
pub(super) fn one_point(mut points: impl Iterator<Item = Point3>, limit: f64) -> Option<Point3> {
    let first = points.next()?;
    points
        .all(|point| point.distance(first) <= limit)
        .then_some(first)
}

pub(super) fn keep_agreeing_point(
    sites: &mut BTreeMap<usize, Option<Point3>>,
    id: usize,
    point: Point3,
) {
    insert_agreeing(sites, id, point, |prior, next| {
        prior.distance(*next) <= ANCHOR_AGREEMENT_MM
    });
}

/// The vertices whose sites agree.
pub(super) fn agreed(sites: Sites) -> KnownVertices {
    let known = |(id, point): (usize, Option<Point3>)| Some((id, point?));
    sites
        .into_iter()
        .map(|(body, vertices)| (body, vertices.into_iter().filter_map(known).collect()))
        .collect()
}

/// The uses of each edge, with the index of the patch.
type EdgeUses<'a> = BTreeMap<usize, Vec<(usize, &'a Use)>>;

pub(super) type KnownVertices = BTreeMap<(usize, usize), BTreeMap<usize, Point3>>;

fn uses_by_edge(patches: &[Patch]) -> BTreeMap<(usize, usize), EdgeUses<'_>> {
    let mut uses = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
    for patch in patches {
        let by_edge = uses.entry(patch.body).or_default();
        for side in &patch.sides {
            let uses = by_edge.entry(side.edge).or_default();
            uses.push((patch.face, side));
        }
    }
    uses
}
