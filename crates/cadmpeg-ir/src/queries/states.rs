// SPDX-License-Identifier: Apache-2.0
//! Resolved states (§5.4, §5.5): an evaluation with content is its chain of
//! bases with each delta applied, down to `Empty` or to the extent of a
//! current state.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::OnceLock;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;

use crate::brep::Topology;
use crate::design::names::{NameEntry, NameKind};
use crate::design::refs::{EntityRef, RecordRef};
use crate::design::scope::at_most_one;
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
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Arena {
            $($arena,)*
        }

        impl Arena {
            pub const fn label(self) -> &'static str {
                match self {
                    $(Self::$arena => stringify!($field),)*
                }
            }

            pub fn from_label(label: &str) -> Option<Self> {
                match label {
                    $(stringify!($field) => Some(Self::$arena),)*
                    _ => None,
                }
            }

            pub fn of_record(record: &RecordRef) -> (Self, &str) {
                match record {
                    $(RecordRef::$arena(id) => (Self::$arena, id.as_str()),)*
                }
            }
        }

        pub fn records(topology: &Topology) -> Vec<(Arena, &str, usize)> {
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
            pub fn copy_into(self, into: &mut Topology) {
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
    pub fn of_entity(entity: &EntityRef) -> (Self, &str) {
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

    pub const fn name_kind(self) -> Option<NameKind> {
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

    /// Bit flag identifying this arena in a `u16` arena mask.
    #[must_use]
    pub const fn bit(self) -> u16 {
        match self {
            Self::Body => 1 << 0,
            Self::Region => 1 << 1,
            Self::Shell => 1 << 2,
            Self::Face => 1 << 3,
            Self::Loop => 1 << 4,
            Self::Coedge => 1 << 5,
            Self::Edge => 1 << 6,
            Self::Vertex => 1 << 7,
            Self::Point => 1 << 8,
            Self::Surface => 1 << 9,
            Self::Curve => 1 << 10,
            Self::Subd => 1 << 11,
            Self::Pcurve => 1 << 12,
            Self::ProceduralSurface => 1 << 13,
            Self::ProceduralCurve => 1 << 14,
        }
    }
}

/// Bitmask covering the 12 topology and geometry arenas (excluding pcurves and
/// procedural constructions).
pub const TOPOLOGY_ARENAS_MASK: u16 = (1 << 12) - 1;

impl fmt::Display for Arena {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Copy)]
pub struct Located<'a> {
    pub arena: Arena,
    topology: &'a Topology,
    index: usize,
    slot: u32,
}

pub struct ExtentSlots<'a> {
    pub slots: Vec<u32>,
    pub names: BTreeMap<&'a EntityRef, &'a NameEntry>,
}

type SlotNames<'a> = HashMap<u32, Vec<(&'a EntityRef, &'a NameEntry)>>;

pub struct Resolver<'a, 'g, 'c> {
    index: &'c DesignRecords<'a>,
    pub graph: &'g RefGraph<'g>,
    geom_slot_by_id: Vec<Option<u32>>,
    shared_extent: Option<&'c super::ExtentIndex<'a>>,
    own_extent: OnceLock<Result<super::ExtentIndex<'a>, super::EditError>>,
    names_by_slot: OnceLock<SlotNames<'g>>,
}

impl<'a: 'g, 'g, 'c> Resolver<'a, 'g, 'c> {
    pub fn new(index: &'c DesignRecords<'a>, graph: &'g RefGraph<'g>) -> Self {
        Self::with_extent(index, graph, None)
    }

    pub fn with_extent(
        index: &'c DesignRecords<'a>,
        graph: &'g RefGraph<'g>,
        shared_extent: Option<&'c super::ExtentIndex<'a>>,
    ) -> Self {
        let ir = index.ir;
        let geom = &ir.geometry;
        let geom_first = graph.first_slot(geom).unwrap_or(0);
        let geom_len = if graph.first_slot(geom).is_some() {
            geom.entity_count()
        } else {
            0
        };
        let mut geom_slot_by_id: Vec<Option<u32>> =
            std::iter::repeat_n(None, graph.record_count()).collect();
        if let Ok(geom_len_u32) = u32::try_from(geom_len) {
            for offset in 0..geom_len_u32 {
                let Some(slot) = geom_first.checked_add(offset) else {
                    break;
                };
                let own = index_from_u32(graph.own(slot));
                if let Some(entry) = geom_slot_by_id.get_mut(own) {
                    if entry.is_none() {
                        *entry = Some(slot);
                    }
                }
            }
        }
        Self {
            index,
            graph,
            geom_slot_by_id,
            shared_extent,
            own_extent: OnceLock::new(),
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

    fn extent_index(&self) -> Result<&super::ExtentIndex<'a>, CodecError> {
        if let Some(index) = self.shared_extent {
            return Ok(index);
        }
        self.own_extent
            .get_or_init(|| super::ExtentIndex::new(&self.index.ir.geometry))
            .as_ref()
            .map_err(CodecError::malformed)
    }
}

impl<'a> Resolver<'a, '_, '_> {
    pub fn graph_for_deltas(
        ctx: &DecodeContext<'_>,
        index: &DesignRecords<'a>,
        ids: Option<&ModelIndex<'_>>,
        deltas: impl Iterator<Item = &'a crate::design::evaluation::StateDelta>,
    ) -> Result<RefGraph<'a>, CodecError> {
        RefGraph::new(
            ctx,
            std::iter::once(&index.ir.geometry).chain(delta_records(deltas)),
            ids,
        )
    }
}

impl<'a: 'g, 'g> Resolver<'a, 'g, '_> {
    pub fn bottom(
        &self,
        checks: bool,
        bottom: Bottom<'_>,
    ) -> Result<Option<State<'g>>, CodecError> {
        let Bottom::Current(scope, position) = bottom else {
            return Ok(Some(State::empty(self.graph)));
        };
        let Some(current) = self.index.scopes.get(scope).and_then(|scope| {
            let states = scope.current.iter();
            at_most_one(states.filter(|current| PositionKey::of(&current.at) == position))
                .ok()
                .flatten()
        }) else {
            return Ok(None);
        };
        let extent = self.geometry_extent(&current.bodies, checks)?;
        Ok(Some(State::bottom_slots(
            checks,
            self.graph,
            &extent.slots,
            extent.names,
            if checks {
                current.poses.iter().collect()
            } else {
                BTreeMap::new()
            },
        )))
    }

    pub fn geometry_extent<'b>(
        &self,
        bodies: impl IntoIterator<Item = &'b BodyId>,
        include_names: bool,
    ) -> Result<ExtentSlots<'g>, CodecError> {
        let reached_slots: Vec<u32> = self
            .extent_index()?
            .ids(bodies)
            .map_err(CodecError::malformed)?
            .into_iter()
            .filter_map(|id| self.geom_slot(id))
            .collect();
        let mut names = BTreeMap::new();
        if !include_names {
            return Ok(ExtentSlots {
                slots: reached_slots,
                names,
            });
        }
        let by_slot = self.names_by_slot();
        for slot in &reached_slots {
            names.extend(by_slot.get(slot).into_iter().flatten().copied());
        }
        Ok(ExtentSlots {
            slots: reached_slots,
            names,
        })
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

pub fn arenas(topology: &Topology) -> HashMap<&str, Arena, FastBuildHasher> {
    let mut arenas = HashMap::default();
    for (arena, id, _) in records(topology) {
        arenas.entry(id).or_insert(arena);
    }
    arenas
}

pub fn delta_records<'a>(
    deltas: impl Iterator<Item = &'a crate::design::evaluation::StateDelta>,
) -> impl Iterator<Item = &'a Topology> {
    deltas.map(|delta| &delta.records)
}

pub mod state;
pub(crate) mod visit;
pub mod walk;
