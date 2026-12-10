// SPDX-License-Identifier: Apache-2.0
//! The records of a state built from the records of the state that the walk
//! decoded right before it.
//!
//! A kept row that is a kept row of the last graph has the record of that
//! row in the records of the last state, where the admission of the record
//! reads no record that changes. The records of the state take those
//! records from the records of the last state. Only the other rows are
//! qualified, transferred and admitted. The records of the last state that
//! the state does not take are those that its step compares.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::ids::{ProceduralCurveId, ProceduralSurfaceId, VertexId};
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::UnknownRecord;

use crate::decode::geometry_admission::{self, Note, Projection};
use crate::history::stored_states::{prefixed, StateRecords};

use super::{
    within, AllKept, AllMatches, Candidates, DirtyArenas, Graph, Kept, Matches, Qualify, ASM_ROW,
    NONE,
};

/// The guards under which a [`Topology`] rewrites the ids of a row.
const TOPOLOGY_ROW: [&str; 2] = ["nested topology identities", "identity rewrite sequence"];

/// The guard under which a sequence rewrites the ids of a row.
const SEQUENCE_ROW: [&str; 1] = ["identity rewrite sequence"];

/// What the admission of the records of a state gave, record by record.
#[derive(Default)]
#[cfg_attr(test, derive(Clone, Debug, PartialEq))]
pub(super) struct Admitted {
    /// The projection of each edge.
    pub(super) edges: Vec<Projection>,
    /// The support notes of each procedural curve.
    pub(super) supports: Vec<Vec<Note>>,
}

/// Where the kept rows of one arena of a state take their records from.
struct Layout {
    /// Of each kept row, its position among the decoded rows; [`NONE`] where
    /// it takes the record of the last state at the position it reuses.
    at: Vec<usize>,
    /// The positions of the records of the last state that no kept row
    /// takes, in order.
    there: Vec<usize>,
    /// The number of records of the last state.
    last: usize,
}

impl Layout {
    /// The layout that decodes the kept rows at the positions `here`, in
    /// order, where the last state holds `last` records. None where a kept
    /// row outside `here` reuses no record of the last state, or one that
    /// another kept row reuses.
    fn new<T>(kept: &Kept, here: &[usize], last: &[T]) -> Option<Self> {
        let mut at = vec![NONE; kept.rows.len()];
        for (decoded, &position) in here.iter().enumerate() {
            *at.get_mut(position)? = decoded;
        }
        let mut taken = vec![false; last.len()];
        for (&at, &reused) in at.iter().zip(&kept.reused) {
            if at == NONE && std::mem::replace(taken.get_mut(reused)?, true) {
                return None;
            }
        }
        let there = taken
            .into_iter()
            .enumerate()
            .filter(|(_, taken)| !taken)
            .map(|(position, _)| position)
            .collect();
        Some(Self {
            at,
            there,
            last: last.len(),
        })
    }

    /// The positions of the kept rows that the layout decodes.
    fn here(&self) -> impl Iterator<Item = usize> + '_ {
        self.at
            .iter()
            .enumerate()
            .filter(|(_, at)| **at != NONE)
            .map(|(position, _)| position)
    }

    fn candidates(&self) -> Candidates {
        Candidates {
            here: self.here().collect(),
            there: self.there.clone(),
        }
    }

    /// The kept row at `position`, of `decoded` and `last`.
    fn get<'a, T>(&self, decoded: &'a [T], last: &'a [T], kept: &Kept, position: usize) -> &'a T {
        match self.at[position] {
            NONE => &last[kept.reused[position]],
            at => &decoded[at],
        }
    }

    /// The kept rows, of `decoded` and of `last`, and the records of `last`
    /// that they do not take.
    fn assemble<T>(&self, kept: &Kept, decoded: Vec<T>, last: Vec<T>) -> (Vec<T>, Vec<T>) {
        let mut decoded = decoded.into_iter();
        let mut last = last.into_iter().map(Some).collect::<Vec<_>>();
        let mut rows = Vec::with_capacity(self.at.len());
        for (&at, &reused) in self.at.iter().zip(&kept.reused) {
            rows.extend(match at {
                NONE => last[reused].take(),
                _ => decoded.next(),
            });
        }
        let removed = self
            .there
            .iter()
            .filter_map(|&position| last[position].take())
            .collect();
        (rows, removed)
    }

    /// The records of the last state that [`Self::assemble`] took into
    /// `rows` and left in `removed`.
    fn restore<T>(&self, kept: &Kept, rows: Vec<T>, removed: Vec<T>) -> Option<Vec<T>> {
        let mut last = Vec::new();
        last.resize_with(self.last, || None);
        for ((row, &at), &reused) in rows.into_iter().zip(&self.at).zip(&kept.reused) {
            if at == NONE {
                *last.get_mut(reused)? = Some(row);
            }
        }
        for (row, &position) in removed.into_iter().zip(&self.there) {
            *last.get_mut(position)? = Some(row);
        }
        last.into_iter().collect()
    }
}

/// The positions of the kept rows of one arena that reuse no kept row of
/// the last graph, that `forced` marks, or whose row `refresh` names.
fn fresh(kept: &Kept, forced: &[bool], refresh: impl Fn(usize) -> bool) -> Vec<usize> {
    kept.rows
        .iter()
        .zip(&kept.reused)
        .enumerate()
        .filter(|(position, (&row, &reused))| {
            reused == NONE || forced.get(*position).copied().unwrap_or(false) || refresh(row)
        })
        .map(|(position, _)| position)
        .collect()
}

/// Of each node of a graph, the kept position of its row in one arena,
/// where the last fill kept it.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct Positions(Vec<usize>);

impl Positions {
    fn fill(&mut self, nodes: usize, matches: &Matches, kept: &Kept) {
        if self.0.len() < nodes {
            self.0.resize(nodes, NONE);
        }
        for (position, &row) in kept.rows.iter().enumerate() {
            if let Some(slot) = matches.keys.get(row).and_then(|&key| self.0.get_mut(key)) {
                *slot = position;
            }
        }
    }

    /// The kept position of the row whose key is `id`.
    fn find(&self, graph: &Graph, matches: &Matches, kept: &Kept, id: &str) -> Option<usize> {
        let node = graph.find(id)?;
        let position = *self.0.get(node)?;
        let row = *kept.rows.get(position)?;
        (matches.keys.get(row) == Some(&node)).then_some(position)
    }
}

/// The positions that the build of the records of a state looks up.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Lookup {
    curves: Positions,
    surfaces: Positions,
    vertices: Positions,
    points: Positions,
}

macro_rules! arenas {
    (
        entities { $($entity:ident: $entity_type:ty,)* }
        procedurals { $($procedural:ident: $procedural_type:ty,)* }
    ) => {
        /// The layout of each arena of a state.
        struct Layouts {
            $($entity: Layout,)*
            $($procedural: Layout,)*
            unknowns: Layout,
        }

        /// The rows of a state that it decodes, arena by arena.
        struct Rows {
            $($entity: Vec<$entity_type>,)*
            $($procedural: Vec<$procedural_type>,)*
            unknowns: Vec<UnknownRecord>,
        }

        /// The records of the last state that a state does not take.
        pub(super) struct Removed {
            pub(super) records: Topology,
            unknowns: Vec<UnknownRecord>,
        }

        impl Layouts {
            /// The layouts that decode the candidates `dirty` and the
            /// unknowns `unknowns`, where `last` holds the records of the
            /// last state.
            fn new(
                kept: &AllKept,
                dirty: &DirtyArenas,
                unknowns: &[usize],
                last: &StateRecords,
            ) -> Option<Self> {
                Some(Self {
                    $($entity: Layout::new(&kept.$entity, &dirty.$entity.here, &last.records.$entity)?,)*
                    $($procedural: Layout::new(&kept.$procedural, &dirty.$procedural.here, &last.records.$procedural)?,)*
                    unknowns: Layout::new(&kept.unknowns, unknowns, &last.unknowns)?,
                })
            }

            fn candidates(&self, dirty: &mut DirtyArenas) {
                $(dirty.$entity = self.$entity.candidates();)*
                $(dirty.$procedural = self.$procedural.candidates();)*
            }

            /// The number of kept records of each arena of a [`Topology`].
            fn counts(&self) -> impl Iterator<Item = usize> + '_ {
                [$(self.$entity.at.len(),)* $(self.$procedural.at.len(),)*].into_iter()
            }

            /// The records of the last state that `records`, `unknowns` and
            /// `removed` took.
            fn restore(
                &self,
                kept: &AllKept,
                mut records: Topology,
                unknowns: Vec<UnknownRecord>,
                mut removed: Removed,
            ) -> Option<(Topology, Vec<UnknownRecord>)> {
                let mut last = Topology::default();
                $(last.$entity = self.$entity.restore(
                    &kept.$entity,
                    std::mem::take(&mut records.$entity),
                    std::mem::take(&mut removed.records.$entity),
                )?;)*
                $(last.$procedural = self.$procedural.restore(
                    &kept.$procedural,
                    std::mem::take(&mut records.$procedural),
                    std::mem::take(&mut removed.records.$procedural),
                )?;)*
                let unknowns = self.unknowns.restore(&kept.unknowns, unknowns, removed.unknowns)?;
                Some((last, unknowns))
            }
        }

        impl Rows {
            /// The rows of `asm` that `layouts` decodes, qualified as
            /// [`super::Patch`] qualifies the kept rows of a graph.
            fn decode(
                ctx: &DecodeContext<'_>,
                qualify: &mut Qualify<'_>,
                asm: &AsmBrep,
                kept: &AllKept,
                layouts: &Layouts,
            ) -> Result<Self, CodecError> {
                within(ctx, &ASM_ROW, || {
                    Ok(Self {
                        $($entity: layouts.$entity.here()
                            .map(|position| qualify.row(ctx, asm.$entity[kept.$entity.rows[position]].clone()))
                            .collect::<Result<_, _>>()?,)*
                        $($procedural: layouts.$procedural.here()
                            .map(|position| {
                                qualify
                                    .row(ctx, asm.$procedural[kept.$procedural.rows[position]].clone())
                                    .map(|(_, procedural)| procedural)
                            })
                            .collect::<Result<_, _>>()?,)*
                        unknowns: layouts.unknowns.here()
                            .map(|position| qualify.row(ctx, asm.unknowns[kept.unknowns.rows[position]].clone()))
                            .collect::<Result<_, _>>()?,
                    })
                })
            }

            /// Rewrites the ids of the rows with `map`, as a [`Topology`]
            /// and a sequence rewrite them.
            fn prefix(
                self,
                ctx: &DecodeContext<'_>,
                map: &mut IdentityMap<'_>,
            ) -> Result<Self, CodecError> {
                Ok(Self {
                    $($entity: self.$entity.into_iter()
                        .map(|row| within(ctx, &TOPOLOGY_ROW, || row.rewrite_identities(ctx, map)))
                        .collect::<Result<_, _>>()?,)*
                    $($procedural: self.$procedural.into_iter()
                        .map(|row| within(ctx, &TOPOLOGY_ROW, || row.rewrite_identities(ctx, map)))
                        .collect::<Result<_, _>>()?,)*
                    unknowns: self.unknowns.into_iter()
                        .map(|row| within(ctx, &SEQUENCE_ROW, || row.rewrite_identities(ctx, map)))
                        .collect::<Result<_, _>>()?,
                })
            }

            /// The kept records of the state, taking the records of `last`
            /// that they reuse, and the records of `last` that they do not
            /// take.
            fn assemble(
                self,
                layouts: &Layouts,
                kept: &AllKept,
                last: &mut StateRecords,
            ) -> (Topology, Vec<UnknownRecord>, Removed) {
                let mut records = Topology::default();
                let mut removed = Topology::default();
                $(
                    (records.$entity, removed.$entity) = layouts.$entity.assemble(
                        &kept.$entity,
                        self.$entity,
                        std::mem::take(&mut last.records.$entity),
                    );
                )*
                $(
                    (records.$procedural, removed.$procedural) = layouts.$procedural.assemble(
                        &kept.$procedural,
                        self.$procedural,
                        std::mem::take(&mut last.records.$procedural),
                    );
                )*
                let (unknowns, removed_unknowns) = layouts.unknowns.assemble(
                    &kept.unknowns,
                    self.unknowns,
                    std::mem::take(&mut last.unknowns),
                );
                (records, unknowns, Removed { records: removed, unknowns: removed_unknowns })
            }
        }
    };
}
arenas!(
    entities {
        bodies: Body, regions: Region, shells: Shell, faces: Face, loops: Loop,
        coedges: Coedge, edges: Edge, vertices: Vertex, points: Point, surfaces: Surface,
        curves: Curve, pcurves: Pcurve,
    }
    procedurals {
        procedural_surfaces: ProceduralSurface,
        procedural_curves: ProceduralCurve,
    }
);

/// What the records of a state are built from.
pub(super) struct Inputs<'i, 'q> {
    pub(super) ctx: &'i DecodeContext<'i>,
    pub(super) qualify: &'i mut Qualify<'q>,
    /// The identity prefix of the document that the scope reads.
    pub(super) prefix: &'i str,
    pub(super) tolerances: &'i Tolerances,
    pub(super) graph: &'i Graph,
    pub(super) lookup: &'i mut Lookup,
    pub(super) asm: &'i AsmBrep,
    pub(super) matches: &'i AllMatches,
    pub(super) kept: &'i AllKept,
    /// The candidates of the state against the last state, which the build
    /// sets to the records it decodes.
    pub(super) dirty: &'i mut DirtyArenas,
    /// The number of kept attributes.
    pub(super) attributes: usize,
}

/// The records of a state built from the records of the last state, and
/// what restores the records of the last state from them.
pub(super) struct Built {
    pub(super) records: Topology,
    pub(super) unknowns: Vec<UnknownRecord>,
    pub(super) notes: Vec<Note>,
    pub(super) projected_ends: usize,
    pub(super) admitted: Admitted,
    pub(super) undo: Undo,
}

/// What restores the records of the last state from the records of a state
/// built from them.
pub(super) struct Undo {
    layouts: Layouts,
    /// The records of the last state without its records and unknowns.
    shell: StateRecords,
    pub(super) removed: Removed,
}

impl Undo {
    /// The records of the last state, from `records` and `unknowns`, the
    /// records of the state built from them.
    pub(super) fn restore(
        self,
        kept: &AllKept,
        records: Topology,
        unknowns: Vec<UnknownRecord>,
    ) -> Option<StateRecords> {
        let Self {
            layouts,
            mut shell,
            removed,
        } = self;
        (shell.records, shell.unknowns) = layouts.restore(kept, records, unknowns, removed)?;
        Some(shell)
    }
}

/// Of each kept procedural record of one arena, the kept position of its
/// owner, where `owner` gives the owner id of a row. None where an owner is
/// not kept or owns two procedural records.
fn owners<'a>(
    lookup: &Positions,
    graph: &Graph,
    matches: &Matches,
    kept: &Kept,
    procedurals: &Kept,
    owner: impl Fn(usize) -> &'a str,
) -> Option<Vec<usize>> {
    let mut owned = vec![false; kept.rows.len()];
    let mut out = Vec::with_capacity(procedurals.rows.len());
    for &row in &procedurals.rows {
        let position = lookup.find(graph, matches, kept, owner(row))?;
        if std::mem::replace(owned.get_mut(position)?, true) {
            return None;
        }
        out.push(position);
    }
    Some(out)
}

/// Whether the procedural records with the ids `procedurals` and the owners
/// `owners` attach to the carriers that state the constructions `carriers`,
/// as `Topology::add_procedural_curves` attaches them: no two procedural
/// records share an id, and no carrier other than its owner states the
/// construction of one.
fn admits<'a>(
    carriers: impl Iterator<Item = Option<&'a str>>,
    procedurals: impl Iterator<Item = &'a str>,
    owners: &[usize],
) -> bool {
    let mut stated = HashMap::<&str, Option<usize>>::new();
    for (position, construction) in carriers.enumerate() {
        if let Some(construction) = construction {
            stated
                .entry(construction)
                .and_modify(|carrier| *carrier = None)
                .or_insert(Some(position));
        }
    }
    let mut ids = HashSet::<&str>::new();
    procedurals.zip(owners).all(|(id, &owner)| {
        ids.insert(id) && stated.get(id).is_none_or(|carrier| *carrier == Some(owner))
    })
}

/// Of each kept edge, whether its projection reads a decoded curve, vertex
/// or point: the edge refers to it, or to a vertex that refers to it.
fn projects_decoded(
    graph: &Graph,
    matches: &AllMatches,
    kept: &AllKept,
    dirty: &DirtyArenas,
) -> Vec<bool> {
    const DECODED: u8 = 1;
    const VERTEX: u8 = 2;
    let mut nodes = vec![0_u8; graph.out.len()];
    let mut mark =
        |matches: &Matches, kept: &Kept, positions: &mut dyn Iterator<Item = usize>, flag: u8| {
            for position in positions {
                let node = kept
                    .rows
                    .get(position)
                    .and_then(|&row| matches.keys.get(row))
                    .and_then(|&key| nodes.get_mut(key));
                if let Some(node) = node {
                    *node |= flag;
                }
            }
        };
    mark(
        &matches.vertices,
        &kept.vertices,
        &mut (0..kept.vertices.rows.len()),
        VERTEX,
    );
    mark(
        &matches.curves,
        &kept.curves,
        &mut dirty.curves.here.iter().copied(),
        DECODED,
    );
    mark(
        &matches.vertices,
        &kept.vertices,
        &mut dirty.vertices.here.iter().copied(),
        DECODED,
    );
    mark(
        &matches.points,
        &kept.points,
        &mut dirty.points.here.iter().copied(),
        DECODED,
    );
    let flags = |node: u32| nodes.get(index_from_u32(node)).copied().unwrap_or(0);
    kept.edges
        .rows
        .iter()
        .map(|&row| {
            let Some(out) = matches
                .edges
                .keys
                .get(row)
                .and_then(|&key| graph.out.get(key))
            else {
                return false;
            };
            out.iter().any(|&node| {
                flags(node) & DECODED != 0
                    || flags(node) & VERTEX != 0
                        && graph.out[index_from_u32(node)]
                            .iter()
                            .any(|&point| flags(point) & DECODED != 0)
            })
        })
        .collect()
}

/// Of each kept row of an arena, the value of `decoded`, in order, where
/// `layout` decodes it, and otherwise the value of `last` at the record it
/// reuses.
fn carry<T: Clone>(layout: &Layout, kept: &Kept, decoded: Vec<T>, last: &[T]) -> Vec<T> {
    let mut decoded = decoded.into_iter();
    layout
        .at
        .iter()
        .zip(&kept.reused)
        .filter_map(|(&at, &reused)| match at {
            NONE => last.get(reused).cloned(),
            _ => decoded.next(),
        })
        .collect()
}

/// The records of a state built from `last`, the records of the state that
/// the walk decoded right before it, whose admission gave `admitted`. None,
/// with `last` left as it is, where the records of the state do not follow
/// record by record from those of the last state: the graph holds a subset
/// curve, a procedural record that reuses no kept row attaches to a carrier
/// that the last state holds, or the kept rows do not match the records of
/// the last state. An error leaves `last` as it is.
pub(super) fn build(
    inputs: Inputs<'_, '_>,
    last: &mut Option<StateRecords>,
    admitted: &Admitted,
) -> Result<Option<Built>, CodecError> {
    let Inputs {
        ctx,
        qualify,
        prefix,
        tolerances,
        graph,
        lookup,
        asm,
        matches,
        kept,
        dirty,
        attributes,
    } = inputs;
    let Some(state) = last.as_ref() else {
        return Ok(None);
    };
    let prior = &state.records;
    let subsets = kept
        .procedural_curves
        .rows
        .iter()
        .any(|&row| matches.procedural_curves.subsets[row]);
    if subsets
        || admitted.edges.len() != prior.edges.len()
        || admitted.supports.len() != prior.procedural_curves.len()
        || !prior.subds.is_empty()
    {
        return Ok(None);
    }

    // A procedural record changes only with its row, except a cache-first
    // spring, whose support check reads other records. An edge projection
    // reads its curve, its vertices and their points.
    let projects = projects_decoded(graph, matches, kept, dirty);
    let edges = fresh(&kept.edges, &projects, |_| false)
        .into_iter()
        .chain(dirty.edges.here.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let candidates = [
        std::mem::replace(&mut dirty.edges.here, edges),
        std::mem::replace(
            &mut dirty.procedural_surfaces.here,
            fresh(&kept.procedural_surfaces, &[], |_| false),
        ),
        std::mem::replace(
            &mut dirty.procedural_curves.here,
            fresh(&kept.procedural_curves, &[], |row| {
                geometry_admission::cache_first(&asm.procedural_curves[row].1)
            }),
        ),
    ];
    let unknowns = fresh(&kept.unknowns, &[], |_| false);
    let layouts = Layouts::new(kept, dirty, &unknowns, state);
    [
        dirty.edges.here,
        dirty.procedural_surfaces.here,
        dirty.procedural_curves.here,
    ] = candidates;
    let Some(layouts) = layouts else {
        return Ok(None);
    };

    let mut rows = Rows::decode(ctx, qualify, asm, kept, &layouts)?;
    if !prefix.is_empty() {
        let mut map = IdentityMap::new(|id: &str| Ok(prefixed(prefix, id)));
        rows = rows.prefix(ctx, &mut map)?;
        map.finish()?;
    }

    let nodes = graph.out.len();
    lookup.curves.fill(nodes, &matches.curves, &kept.curves);
    lookup
        .surfaces
        .fill(nodes, &matches.surfaces, &kept.surfaces);
    lookup
        .vertices
        .fill(nodes, &matches.vertices, &kept.vertices);
    lookup.points.fill(nodes, &matches.points, &kept.points);

    // Each procedural record attaches to its owner as the transfer attaches
    // it. A decoded owner takes it again; a record of the last state holds
    // it already.
    let unowned = || CodecError::malformed("an F3D procedural record has no unique owner");
    let curve_owners = owners(
        &lookup.curves,
        graph,
        &matches.curves,
        &kept.curves,
        &kept.procedural_curves,
        |row| asm.procedural_curves[row].0.as_str(),
    )
    .ok_or_else(unowned)?;
    let surface_owners = owners(
        &lookup.surfaces,
        graph,
        &matches.surfaces,
        &kept.surfaces,
        &kept.procedural_surfaces,
        |row| asm.procedural_surfaces[row].0.as_str(),
    )
    .ok_or_else(unowned)?;
    let attach_error = |error: cadmpeg_ir::document::ProceduralCarrierError| {
        CodecError::malformed(error.to_string())
    };
    for (position, &owner) in curve_owners.iter().enumerate() {
        let at = layouts.curves.at[owner];
        if at == NONE {
            if kept.procedural_curves.reused[position] == NONE {
                return Ok(None);
            }
            continue;
        }
        let procedural = layouts
            .procedural_curves
            .get(
                &rows.procedural_curves,
                &prior.procedural_curves,
                &kept.procedural_curves,
                position,
            )
            .clone();
        let mut alone = Topology::default();
        alone.curves.push(rows.curves[at].clone());
        let owner = rows.curves[at].id.clone();
        alone
            .add_procedural_curve(&owner, procedural)
            .map_err(attach_error)?;
        rows.curves[at] = alone.curves.swap_remove(0);
    }
    for (position, &owner) in surface_owners.iter().enumerate() {
        let at = layouts.surfaces.at[owner];
        if at == NONE {
            if kept.procedural_surfaces.reused[position] == NONE {
                return Ok(None);
            }
            continue;
        }
        let procedural = layouts
            .procedural_surfaces
            .get(
                &rows.procedural_surfaces,
                &prior.procedural_surfaces,
                &kept.procedural_surfaces,
                position,
            )
            .clone();
        let mut alone = Topology::default();
        alone.surfaces.push(rows.surfaces[at].clone());
        let owner = rows.surfaces[at].id.clone();
        alone
            .add_procedural_surface(&owner, procedural)
            .map_err(attach_error)?;
        rows.surfaces[at] = alone.surfaces.swap_remove(0);
    }
    let curves_attach = admits(
        (0..kept.curves.rows.len()).map(|position| {
            layouts
                .curves
                .get(&rows.curves, &prior.curves, &kept.curves, position)
                .geometry
                .procedural_construction()
                .map(ProceduralCurveId::as_str)
        }),
        (0..kept.procedural_curves.rows.len()).map(|position| {
            layouts
                .procedural_curves
                .get(
                    &rows.procedural_curves,
                    &prior.procedural_curves,
                    &kept.procedural_curves,
                    position,
                )
                .id
                .as_str()
        }),
        &curve_owners,
    );
    let surfaces_attach = admits(
        (0..kept.surfaces.rows.len()).map(|position| {
            layouts
                .surfaces
                .get(&rows.surfaces, &prior.surfaces, &kept.surfaces, position)
                .geometry
                .procedural_construction()
                .map(ProceduralSurfaceId::as_str)
        }),
        (0..kept.procedural_surfaces.rows.len()).map(|position| {
            layouts
                .procedural_surfaces
                .get(
                    &rows.procedural_surfaces,
                    &prior.procedural_surfaces,
                    &kept.procedural_surfaces,
                    position,
                )
                .id
                .as_str()
        }),
        &surface_owners,
    );
    if !(curves_attach && surfaces_attach) {
        return Err(CodecError::malformed(
            "an F3D procedural construction is stated by another carrier",
        ));
    }

    // Each decoded edge projects its endpoints onto its line.
    let linear = tolerances.linear.get();
    let mut projections = Vec::with_capacity(rows.edges.len());
    let mut edges = std::mem::take(&mut rows.edges);
    for position in layouts.edges.here() {
        let row = &asm.edges[kept.edges.rows[position]];
        let line = row
            .curve()
            .and_then(|id| {
                lookup
                    .curves
                    .find(graph, &matches.curves, &kept.curves, id.as_str())
            })
            .and_then(|at| {
                geometry_admission::line(layouts.curves.get(
                    &rows.curves,
                    &prior.curves,
                    &kept.curves,
                    at,
                ))
            });
        let end = |id: &VertexId| {
            let at = lookup
                .vertices
                .find(graph, &matches.vertices, &kept.vertices, id.as_str())?;
            let vertex = layouts
                .vertices
                .get(&rows.vertices, &prior.vertices, &kept.vertices, at);
            let point = asm.vertices[kept.vertices.rows[at]].point.as_str();
            let point = lookup
                .points
                .find(graph, &matches.points, &kept.points, point)
                .map(|at| {
                    layouts
                        .points
                        .get(&rows.points, &prior.points, &kept.points, at)
                });
            Some((vertex, point))
        };
        let ends = row
            .ends
            .as_ref()
            .map(|ends| [end(&ends.start), end(&ends.end)])
            .unwrap_or_default();
        let edge = &mut edges[layouts.edges.at[position]];
        projections.push(geometry_admission::project_edge(edge, linear, line, ends)?);
    }
    rows.edges = edges;
    let supports = rows
        .procedural_curves
        .iter()
        .map(|curve| {
            let mut notes = Vec::new();
            geometry_admission::support_notes(curve, &mut notes);
            notes
        })
        .collect::<Vec<_>>();

    let count = layouts
        .counts()
        .chain([attributes])
        .try_fold(0_u64, |total, count| {
            total
                .checked_add(u64_from_index(count))
                .ok_or_else(|| CodecError::malformed("ASM entity count overflows u64"))
        })?;
    ctx.charge_entities(count, "admit ASM entities")?;

    let admission = Admitted {
        edges: carry(&layouts.edges, &kept.edges, projections, &admitted.edges),
        supports: carry(
            &layouts.procedural_curves,
            &kept.procedural_curves,
            supports,
            &admitted.supports,
        ),
    };
    let Some(mut shell) = last.take() else {
        return Ok(None);
    };
    let (mut records, unknowns, removed) = rows.assemble(&layouts, kept, &mut shell);
    layouts.candidates(dirty);
    let undo = Undo {
        layouts,
        shell,
        removed,
    };

    // The support checks of the cache-first springs read the records as the
    // model admission reads them.
    let mut replaced = Vec::new();
    if records
        .procedural_curves
        .iter()
        .any(geometry_admission::cache_first)
    {
        let mut ir = CadIr::empty();
        ir.tolerances = *tolerances;
        ir.geometry = records;
        let checked = geometry_admission::spring_supports(ctx, &ir);
        records = std::mem::take(&mut ir.geometry);
        match checked {
            Ok(replacements) => {
                for (slot, replacement) in replacements {
                    records.procedural_curves[slot]
                        .replace_definition(ProceduralCurveDefinition::Spring(replacement));
                    replaced.push(slot);
                }
            }
            Err(error) => {
                *last = undo.restore(kept, records, unknowns);
                return Err(error);
            }
        }
    }

    let mut notes = Vec::new();
    let mut projected_ends = 0;
    for projection in &admission.edges {
        projected_ends += projection.projected;
        notes.extend(projection.notes.iter().cloned());
    }
    notes.extend(admission.supports.iter().flatten().cloned());
    notes.extend(replaced.into_iter().map(|slot| Note::SpringPcurve {
        curve: records.procedural_curves[slot].id.as_str().to_owned(),
    }));
    Ok(Some(Built {
        records,
        unknowns,
        notes,
        projected_ends,
        admitted: admission,
        undo,
    }))
}
