// SPDX-License-Identifier: Apache-2.0
//! Resolved states (§5.4, §5.5): an evaluation with content is its chain of
//! bases with each delta applied, down to `Empty` or to the extent of a
//! current state.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::OnceLock;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;

use crate::design::names::{NameEntry, NameKind};
use crate::design::refs::{EntityRef, RecordRef};
use crate::document::Topology;
use crate::identity_hash::FastBuildHasher;
use crate::ids::BodyId;
use crate::index::identities::IdentitySet;
use crate::index::ModelIndex;
use crate::queries::design::{DesignRecords, PositionKey};
use crate::schema::EntitySchema;
use state::{RefGraph, State};
use walk::Bottom;

macro_rules! topology_arenas {
    ($target:ident) => {
        $target! {
            bodies: Body,
            regions: Region,
            shells: Shell,
            faces: Face,
            loops: Loop,
            coedges: Coedge,
            edges: Edge,
            vertices: Vertex,
            points: Point,
            surfaces: Surface,
            curves: Curve,
            subds: Subd,
            pcurves: Pcurve,
            procedural_surfaces: ProceduralSurface,
            procedural_curves: ProceduralCurve,
        }
    };
}

macro_rules! declare_arenas {
    ($($field:ident: $arena:ident,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Arena {
            $($arena,)*
        }

        impl Arena {
            pub(crate) const fn label(self) -> &'static str {
                match self {
                    $(Self::$arena => stringify!($field),)*
                }
            }

            pub(crate) fn of_record(record: &RecordRef) -> (Self, &str) {
                match record {
                    $(RecordRef::$arena(id) => (Self::$arena, id.as_str()),)*
                }
            }
        }

        pub(crate) fn records(topology: &Topology) -> Vec<(Arena, &str, usize)> {
            let mut records = Vec::new();
            $(for (at, record) in topology.$field.iter().enumerate() {
                records.push((Arena::$arena, EntitySchema::identity(record), at));
            })*
            records
        }

        fn reserve_arenas(into: &mut Topology, records: &[Located<'_>]) {
            #[derive(Default)]
            struct Counts {
                $($field: usize,)*
            }
            let mut counts = Counts::default();
            for located in records {
                match located.arena {
                    $(Arena::$arena => counts.$field += 1,)*
                }
            }
            $(if counts.$field > 0 {
                into.$field.reserve_exact(counts.$field);
            })*
        }

        impl Located<'_> {
            pub(crate) fn copy_into(self, into: &mut Topology) {
                match self.arena {
                    $(Arena::$arena => into
                        .$field
                        .extend(self.topology.$field.get(self.index).cloned()),)*
                }
            }

            fn visit_references(
                self,
                ctx: &DecodeContext<'_>,
                visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
            ) -> Result<(), CodecError> {
                match self.arena {
                    $(Arena::$arena => match self.topology.$field.get(self.index) {
                        Some(record) => record.visit_references(ctx, visitor),
                        None => Ok(()),
                    },)*
                }
            }
        }
    };
}
topology_arenas!(declare_arenas);

impl Arena {
    pub(crate) fn of_entity(entity: &EntityRef) -> (Self, &str) {
        match entity {
            EntityRef::Body(id) => (Self::Body, id.as_str()),
            EntityRef::Face(id) => (Self::Face, id.as_str()),
            EntityRef::Edge(id) => (Self::Edge, id.as_str()),
            EntityRef::Vertex(id) => (Self::Vertex, id.as_str()),
            EntityRef::Surface(id) => (Self::Surface, id.as_str()),
            EntityRef::Curve(id) => (Self::Curve, id.as_str()),
            EntityRef::Subd(id) => (Self::Subd, id.as_str()),
        }
    }

    pub(crate) const fn name_kind(self) -> Option<NameKind> {
        match self {
            Self::Body => Some(NameKind::Body),
            Self::Face => Some(NameKind::Face),
            Self::Edge => Some(NameKind::Edge),
            Self::Vertex => Some(NameKind::Vertex),
            Self::Surface => Some(NameKind::Surface),
            Self::Curve => Some(NameKind::Curve),
            _ => None,
        }
    }
}

impl fmt::Display for Arena {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Located<'a> {
    pub(crate) arena: Arena,
    topology: &'a Topology,
    index: usize,
    slot: u32,
}

pub(crate) struct ExtentSlots<'a> {
    pub(crate) slots: Vec<u32>,
    pub(crate) names: BTreeMap<&'a EntityRef, &'a NameEntry>,
}

type SlotNames<'a> = HashMap<u32, Vec<(&'a EntityRef, &'a NameEntry)>>;

pub(crate) struct Resolver<'a, 'g, 'c> {
    index: &'c DesignRecords<'a>,
    pub(crate) graph: &'g RefGraph<'g>,
    geom_first: u32,
    geom_len: usize,
    geom_slot_by_id: Vec<Option<u32>>,
    derived_child_offsets: Vec<u32>,
    derived_child_slots: Vec<u32>,
    names_by_slot: OnceLock<SlotNames<'g>>,
}

impl<'a: 'g, 'g, 'c> Resolver<'a, 'g, 'c> {
    pub(crate) fn new(index: &'c DesignRecords<'a>, graph: &'g RefGraph<'g>) -> Self {
        let ir = index.ir;
        let geom = &ir.geometry;
        let geom_first = graph.first_slot(geom).unwrap_or(0);
        let geom_len = if graph.first_slot(geom).is_some() {
            geom.bodies.len()
                + geom.regions.len()
                + geom.shells.len()
                + geom.faces.len()
                + geom.loops.len()
                + geom.coedges.len()
                + geom.edges.len()
                + geom.vertices.len()
                + geom.points.len()
                + geom.surfaces.len()
                + geom.curves.len()
                + geom.subds.len()
                + geom.pcurves.len()
                + geom.procedural_surfaces.len()
                + geom.procedural_curves.len()
        } else {
            0
        };
        let mut geom_slot_by_id: Vec<Option<u32>> =
            std::iter::repeat_n(None, graph.record_count()).collect();
        if let Ok(geom_len_u32) = u32::try_from(geom_len) {
            for offset in 0..geom_len_u32 {
                let slot = geom_first + offset;
                let own = index_from_u32(graph.own(slot));
                if let Some(entry) = geom_slot_by_id.get_mut(own) {
                    if entry.is_none() {
                        *entry = Some(slot);
                    }
                }
            }
        }
        let (derived_child_offsets, derived_child_slots) =
            build_derived_children_csr(geom, graph, geom_first, geom_len, &geom_slot_by_id);
        Self {
            index,
            graph,
            geom_first,
            geom_len,
            geom_slot_by_id,
            derived_child_offsets,
            derived_child_slots,
            names_by_slot: OnceLock::new(),
        }
    }

    fn names_by_slot(&self) -> &SlotNames<'g> {
        self.names_by_slot.get_or_init(|| {
            let mut by_slot = SlotNames::new();
            for (entity, entry) in self.index.ir.design.names.entries() {
                let (arena, id) = Arena::of_entity(entity);
                if let Some(slot) = self.geom_slot(id) {
                    if self.graph.located(slot).arena == arena {
                        by_slot.entry(slot).or_default().push((entity, entry));
                    }
                }
            }
            by_slot
        })
    }

    #[inline]
    fn geom_slot_for_id(&self, id_idx: u32) -> Option<u32> {
        self.geom_slot_by_id
            .get(index_from_u32(id_idx))
            .copied()
            .flatten()
    }

    #[inline]
    fn geom_slot(&self, id: &str) -> Option<u32> {
        self.geom_slot_for_id(self.graph.id(id)?)
    }

    #[inline]
    fn derived_children_slots(&self, slot: u32) -> &[u32] {
        let local = index_from_u32(slot - self.geom_first);
        let start = index_from_u32(self.derived_child_offsets[local]);
        let end = index_from_u32(self.derived_child_offsets[local + 1]);
        &self.derived_child_slots[start..end]
    }
}

const CHILD_CHUNK: usize = 2048;

fn build_derived_children_csr(
    geom: &Topology,
    graph: &RefGraph<'_>,
    geom_first: u32,
    geom_len: usize,
    geom_slot_by_id: &[Option<u32>],
) -> (Vec<u32>, Vec<u32>) {
    if geom_len == 0 {
        return (vec![0], Vec::new());
    }
    let lookup_slot = |id: &str| -> Option<u32> {
        graph
            .id(id)
            .and_then(|idx| geom_slot_by_id.get(index_from_u32(idx)).copied().flatten())
    };
    let (Ok(body_count_u32), Ok(region_count_u32), Ok(shell_count_u32)) = (
        u32::try_from(geom.bodies.len()),
        u32::try_from(geom.regions.len()),
        u32::try_from(geom.shells.len()),
    ) else {
        return (
            std::iter::repeat_n(0_u32, geom_len + 1).collect(),
            Vec::new(),
        );
    };
    let region_base = geom_first + body_count_u32;
    let face_base = region_base + region_count_u32 + shell_count_u32;
    let pair = |parent: &str, arena: Arena, base: u32, at: usize| -> Option<(u32, u32)> {
        let parent_slot = lookup_slot(parent)?;
        if graph.located(parent_slot).arena != arena {
            return None;
        }
        let own = index_from_u32(graph.own(base + u32::try_from(at).ok()?));
        let child_slot = geom_slot_by_id.get(own).copied().flatten()?;
        Some((parent_slot - geom_first, child_slot))
    };
    let children = geom.regions.len() + geom.faces.len();
    let pairs = Schedule::at_once(cadmpeg_core::parallelism())
        .when(children >= 8192)
        .map(children.div_ceil(CHILD_CHUNK), |chunk| {
            let start = chunk * CHILD_CHUNK;
            (start..children.min(start + CHILD_CHUNK))
                .filter_map(|at| match at.checked_sub(geom.regions.len()) {
                    None => pair(geom.regions[at].body.as_str(), Arena::Body, region_base, at),
                    Some(at) => pair(geom.faces[at].shell.as_str(), Arena::Shell, face_base, at),
                })
                .collect::<Vec<_>>()
        })
        .concat();
    let mut offsets: Vec<u32> = std::iter::repeat_n(0_u32, geom_len + 1).collect();
    for &(parent_local, _) in &pairs {
        offsets[index_from_u32(parent_local) + 1] += 1;
    }
    let mut running = 0_u32;
    for slot in &mut offsets[1..] {
        running += *slot;
        *slot = running;
    }
    let mut slots = vec![0_u32; pairs.len()];
    let mut cursor = offsets[..geom_len].to_vec();
    for (parent_local, child_slot) in pairs {
        let local_idx = index_from_u32(parent_local);
        let pos = index_from_u32(cursor[local_idx]);
        slots[pos] = child_slot;
        cursor[local_idx] += 1;
    }
    (offsets, slots)
}

impl<'a: 'g, 'g> Resolver<'a, 'g, '_> {
    pub(crate) fn bottom(&self, checks: bool, bottom: Bottom<'_>) -> Option<State<'g>> {
        let Bottom::Current(scope, position) = bottom else {
            return Some(State::empty(self.graph));
        };
        let current = self.index.scopes.get(scope).and_then(|scope| {
            scope
                .current
                .iter()
                .find(|current| PositionKey::of(&current.at) == position)
        })?;
        let extent = self.geometry_extent(&current.bodies, checks);
        Some(State::bottom_slots(
            checks,
            self.graph,
            &extent.slots,
            extent.names,
            if checks {
                current.poses.iter().collect()
            } else {
                BTreeMap::new()
            },
        ))
    }

    pub(crate) fn geometry_extent<'b>(
        &self,
        bodies: impl IntoIterator<Item = &'b BodyId>,
        include_names: bool,
    ) -> ExtentSlots<'g> {
        let mut visited: Vec<u64> =
            std::iter::repeat_n(0_u64, self.geom_len.div_ceil(64)).collect();
        let mut reached_slots = Vec::new();
        let mut pending: Vec<u32> = Vec::new();
        let mark_and_push = |slot: u32, visited: &mut [u64], pending: &mut Vec<u32>, first: u32| {
            let local = index_from_u32(slot - first);
            let word = local >> 6;
            let mask = 1_u64 << (local & 63);
            if (visited[word] & mask) == 0 {
                visited[word] |= mask;
                pending.push(slot);
            }
        };
        for body in bodies {
            if let Some(slot) = self.geom_slot(body.as_str()) {
                mark_and_push(slot, &mut visited, &mut pending, self.geom_first);
            }
        }
        while let Some(slot) = pending.pop() {
            reached_slots.push(slot);
            for &child in self.derived_children_slots(slot) {
                mark_and_push(child, &mut visited, &mut pending, self.geom_first);
            }
            for &target in self.graph.targets(slot) {
                if let Some(target_slot) = self.geom_slot_for_id(target) {
                    mark_and_push(target_slot, &mut visited, &mut pending, self.geom_first);
                }
            }
        }
        let mut names = BTreeMap::new();
        if !include_names {
            return ExtentSlots {
                slots: reached_slots,
                names,
            };
        }
        let by_slot = self.names_by_slot();
        for slot in &reached_slots {
            names.extend(by_slot.get(slot).into_iter().flatten().copied());
        }
        ExtentSlots {
            slots: reached_slots,
            names,
        }
    }
}

pub(crate) fn leaves_state(
    held: bool,
    target: &str,
    topology: &impl IdentitySet,
    ids: &ModelIndex<'_>,
) -> bool {
    !held && (topology.contains(target) || !IdentitySet::contains(ids, target))
}

pub(crate) fn arenas(topology: &Topology) -> HashMap<&str, Arena, FastBuildHasher> {
    let mut arenas = HashMap::default();
    for (arena, id, _) in records(topology) {
        arenas.entry(id).or_insert(arena);
    }
    arenas
}

pub(crate) fn delta_records<'a>(
    deltas: impl Iterator<Item = &'a crate::design::evaluation::StateDelta>,
) -> impl Iterator<Item = &'a Topology> {
    deltas.map(|delta| &delta.records)
}

pub(crate) mod state;
pub(crate) mod visit;
pub(crate) mod walk;
