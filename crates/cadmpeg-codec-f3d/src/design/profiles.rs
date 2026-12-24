// SPDX-License-Identifier: Apache-2.0
//! What the operands of a feature select in sketches and in states.

use std::collections::HashSet;
use std::hash::Hash;
use std::ops::{Deref, DerefMut};

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::regions::TrimmedUse;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::FaceId;

use crate::design::sketches::{Sketch, SketchEntityUse};

const EMPTY: &str = "a selection has no member";
const REPEATED: &str = "a selection names a member twice";

/// Members in source order, at least one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct NonEmpty<T>(Vec<T>);

impl<T> TryFrom<Vec<T>> for NonEmpty<T> {
    type Error = &'static str;

    fn try_from(members: Vec<T>) -> Result<Self, Self::Error> {
        if members.is_empty() {
            return Err(EMPTY);
        }
        Ok(Self(members))
    }
}

impl<T: Eq + Hash> NonEmpty<T> {
    fn distinct(members: Vec<T>) -> Result<Self, &'static str> {
        let mut seen = HashSet::new();
        if !members.iter().all(|member| seen.insert(member)) {
            return Err(REPEATED);
        }
        Self::try_from(members)
    }
}

impl<T> NonEmpty<T> {
    pub(crate) fn as_slice(&self) -> &[T] {
        &self.0
    }
}

impl<T> Deref for NonEmpty<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> DerefMut for NonEmpty<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

impl<T> IntoIterator for NonEmpty<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a NonEmpty<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// One directed use of a sketch curve in a ring.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchProfileBoundaryUse {
    pub(crate) entity: SketchEntityId,
    /// The parameters of the curve that the ring runs, from 0 to 1 on a line
    /// and in radians on an arc, a circle and an ellipse.
    pub(crate) parameter_range: DirectedParameterRange,
    pub(crate) reversed: bool,
}

// DirectedParameterRange admits only finite endpoints; signed zeros compare equal.
impl Eq for SketchProfileBoundaryUse {}

impl SketchProfileBoundaryUse {
    pub(crate) fn interval_key(&self) -> (&SketchEntityId, [u64; 2]) {
        (
            &self.entity,
            self.parameter_range
                .endpoints()
                .map(|x| if x == 0.0 { 0 } else { x.to_bits() }),
        )
    }
}

impl Hash for SketchProfileBoundaryUse {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.interval_key().hash(state);
        self.reversed.hash(state);
    }
}

impl<'a> From<&'a SketchProfileBoundaryUse> for TrimmedUse<'a> {
    fn from(usage: &'a SketchProfileBoundaryUse) -> Self {
        let [start, end] = usage.parameter_range.endpoints();
        Self {
            entity: &usage.entity,
            interval: [start, end],
            // The parameters descend along an arc that runs clockwise, and the
            // neutral arc runs the other way.
            reversed: usage.reversed != (end < start),
        }
    }
}

/// One connected region of a sketch.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum SketchProfileRegion {
    /// Whole loops of the sketch.
    Loops { loops: SketchProfileLoops },
    /// Rings that change curve where curves cross.
    Trimmed {
        outer_boundary: NonEmpty<SketchProfileBoundaryUse>,
        hole_boundaries: Vec<NonEmpty<SketchProfileBoundaryUse>>,
    },
}

/// The indices of the loops that bound a region: distinct holes, none of which
/// is the outer loop.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SketchProfileLoops {
    outer: u32,
    holes: Vec<u32>,
}

impl SketchProfileLoops {
    fn new(outer: u32, holes: Vec<u32>) -> Result<Self, &'static str> {
        let mut seen = HashSet::from([outer]);
        if !holes.iter().all(|hole| seen.insert(*hole)) {
            return Err(REPEATED);
        }
        Ok(Self { outer, holes })
    }

    /// The loops that stored `rings` name, each with the index of its loop and
    /// whether it is a hole. `None` when a ring names no loop, when a loop
    /// repeats, and unless exactly one ring is not a hole.
    pub(crate) fn of_rings(rings: impl IntoIterator<Item = Option<(u32, bool)>>) -> Option<Self> {
        let mut outer = None;
        let mut holes = Vec::new();
        for ring in rings {
            let (index, hole) = ring?;
            if hole {
                holes.push(index);
            } else if outer.replace(index).is_some() {
                return None;
            }
        }
        Self::new(outer?, holes).ok()
    }

    pub(crate) fn outer(&self) -> u32 {
        self.outer
    }

    pub(crate) fn holes(&self) -> &[u32] {
        &self.holes
    }

    /// The outer loop, then each hole.
    pub(crate) fn indices(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::once(self.outer).chain(self.holes.iter().copied())
    }
}

/// One closed ring of a region.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RegionRing<'a> {
    Loop(&'a [SketchEntityUse]),
    Trimmed(&'a [SketchProfileBoundaryUse]),
}

impl<'a> RegionRing<'a> {
    /// The curve of each use of the ring.
    pub(crate) fn curves(self) -> impl Iterator<Item = &'a SketchEntityId> {
        let (whole, trimmed) = match self {
            Self::Loop(uses) => (uses, Default::default()),
            Self::Trimmed(uses) => (Default::default(), uses),
        };
        whole
            .iter()
            .map(|use_| &use_.entity)
            .chain(trimmed.iter().map(|use_| &use_.entity))
    }
}

impl SketchProfileRegion {
    pub(crate) fn loops(outer: u32, holes: Vec<u32>) -> Result<Self, &'static str> {
        let loops = SketchProfileLoops::new(outer, holes)?;
        Ok(Self::Loops { loops })
    }

    pub(crate) fn trimmed(
        outer: Vec<SketchProfileBoundaryUse>,
        holes: Vec<Vec<SketchProfileBoundaryUse>>,
    ) -> Result<Self, &'static str> {
        Ok(Self::Trimmed {
            outer_boundary: outer.try_into()?,
            hole_boundaries: holes
                .into_iter()
                .map(NonEmpty::try_from)
                .collect::<Result<_, _>>()?,
        })
    }

    /// The outer ring, then each hole. `None` when `sketch` lacks a loop.
    pub(crate) fn rings<'a>(&'a self, sketch: &'a Sketch) -> Option<Vec<RegionRing<'a>>> {
        match self {
            Self::Loops { loops } => loops
                .indices()
                .map(|index| {
                    let profile = sketch.profiles.get(usize::try_from(index).ok()?)?;
                    Some(RegionRing::Loop(profile))
                })
                .collect(),
            Self::Trimmed {
                outer_boundary,
                hole_boundaries,
            } => Some(
                std::iter::once(outer_boundary)
                    .chain(hole_boundaries)
                    .map(|boundary| RegionRing::Trimmed(boundary))
                    .collect(),
            ),
        }
    }

    /// The uses of the trimmed rings. A region of whole loops has none.
    pub(crate) fn trimmed_uses(&self) -> impl Iterator<Item = &SketchProfileBoundaryUse> {
        let (outer, holes) = match self {
            Self::Trimmed {
                outer_boundary,
                hole_boundaries,
            } => (outer_boundary.as_slice(), hole_boundaries.as_slice()),
            Self::Loops { .. } => Default::default(),
        };
        outer.iter().chain(holes.iter().flatten())
    }
}

/// A profile that selects nothing of a spatial sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlanarProfileRef {
    /// The record that selects the profile, which is not resolved.
    Native(String),
    /// Every loop of a sketch.
    Sketch(SketchId),
    /// Loops of a sketch, by index.
    SketchProfiles {
        sketch: SketchId,
        profiles: NonEmpty<u32>,
    },
    SketchRegions {
        sketch: SketchId,
        regions: NonEmpty<SketchProfileRegion>,
    },
    SketchEntities {
        sketch: SketchId,
        entities: NonEmpty<SketchEntityId>,
    },
    /// The records that select the profile in a known sketch.
    SketchSelection {
        sketch: SketchId,
        selections: NonEmpty<String>,
    },
    /// Faces of a history state, and the groups that select them.
    HistoricalFaces {
        state_id: i64,
        slots: NonEmpty<i64>,
        native: NonEmpty<String>,
    },
    /// Faces of the bodies of the design.
    Faces(Vec<FaceId>),
}

impl PlanarProfileRef {
    pub(crate) fn sketch_profiles(
        sketch: SketchId,
        profiles: Vec<u32>,
    ) -> Result<Self, &'static str> {
        let profiles = NonEmpty::distinct(profiles)?;
        Ok(Self::SketchProfiles { sketch, profiles })
    }

    pub(crate) fn sketch_regions(
        sketch: SketchId,
        regions: Vec<SketchProfileRegion>,
    ) -> Result<Self, &'static str> {
        let regions = NonEmpty::distinct(regions)?;
        Ok(Self::SketchRegions { sketch, regions })
    }

    pub(crate) fn sketch_entities(
        sketch: SketchId,
        entities: Vec<SketchEntityId>,
    ) -> Result<Self, &'static str> {
        let entities = NonEmpty::distinct(entities)?;
        Ok(Self::SketchEntities { sketch, entities })
    }

    pub(crate) fn sketch_selection(
        sketch: SketchId,
        selections: Vec<String>,
    ) -> Result<Self, &'static str> {
        let selections = NonEmpty::distinct(selections)?;
        Ok(Self::SketchSelection { sketch, selections })
    }

    pub(crate) fn historical_faces(
        state_id: i64,
        slots: Vec<i64>,
        native: Vec<String>,
    ) -> Result<Self, &'static str> {
        Ok(Self::HistoricalFaces {
            state_id,
            slots: NonEmpty::distinct(slots)?,
            native: NonEmpty::distinct(native)?,
        })
    }

    /// The sketch that the profile lies in.
    pub(crate) fn sketch(&self) -> Option<&SketchId> {
        match self {
            Self::Sketch(sketch)
            | Self::SketchProfiles { sketch, .. }
            | Self::SketchRegions { sketch, .. }
            | Self::SketchEntities { sketch, .. }
            | Self::SketchSelection { sketch, .. } => Some(sketch),
            Self::Native(_) | Self::HistoricalFaces { .. } | Self::Faces(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ProfileRef {
    /// Loops of a spatial sketch, by index.
    SpatialSketchProfiles {
        sketch: SpatialSketchId,
        profiles: NonEmpty<u32>,
    },
    /// Curves of a spatial sketch, in boundary or path order.
    SpatialSketchEntities {
        sketch: SpatialSketchId,
        entities: NonEmpty<SpatialSketchEntityId>,
    },
    /// The records that select the profile in a known spatial sketch.
    SpatialSketchSelection {
        sketch: SpatialSketchId,
        selections: NonEmpty<String>,
    },
    Planar(PlanarProfileRef),
}

impl ProfileRef {
    pub(crate) fn spatial_sketch_profiles(
        sketch: SpatialSketchId,
        profiles: Vec<u32>,
    ) -> Result<Self, &'static str> {
        let profiles = NonEmpty::distinct(profiles)?;
        Ok(Self::SpatialSketchProfiles { sketch, profiles })
    }

    pub(crate) fn spatial_sketch_entities(
        sketch: SpatialSketchId,
        entities: Vec<SpatialSketchEntityId>,
    ) -> Result<Self, &'static str> {
        let entities = NonEmpty::distinct(entities)?;
        Ok(Self::SpatialSketchEntities { sketch, entities })
    }

    pub(crate) fn spatial_sketch_selection(
        sketch: SpatialSketchId,
        selections: Vec<String>,
    ) -> Result<Self, &'static str> {
        let selections = NonEmpty::distinct(selections)?;
        Ok(Self::SpatialSketchSelection { sketch, selections })
    }

    pub(crate) fn planar(&self) -> Option<&PlanarProfileRef> {
        match self {
            Self::Planar(profile) => Some(profile),
            _ => None,
        }
    }
}

/// Curves of one sketch in path order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PathCurves {
    Sketch {
        sketch: SketchId,
        curves: NonEmpty<SketchEntityId>,
    },
    Spatial {
        sketch: SpatialSketchId,
        curves: NonEmpty<SpatialSketchEntityId>,
    },
}

impl PathCurves {
    pub(crate) fn sketch(
        sketch: SketchId,
        curves: Vec<SketchEntityId>,
    ) -> Result<Self, &'static str> {
        let curves = NonEmpty::distinct(curves)?;
        Ok(Self::Sketch { sketch, curves })
    }

    pub(crate) fn spatial(
        sketch: SpatialSketchId,
        curves: Vec<SpatialSketchEntityId>,
    ) -> Result<Self, &'static str> {
        let curves = NonEmpty::distinct(curves)?;
        Ok(Self::Spatial { sketch, curves })
    }
}

#[cfg(test)]
mod tests;
