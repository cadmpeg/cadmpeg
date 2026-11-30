// SPDX-License-Identifier: Apache-2.0
//! Codec reads of body operands, profiles, and stored bodies.
//!
//! Design states these. The v10 selections and profiles filled afterwards are
//! copies of the same reads.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::features::profiles::{
    PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion,
};
use cadmpeg_ir::features::selections::{BodySelection, DistinctMembers, NativeSelections};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};

use super::ProjectionIndex;

/// The record form of one body operand, before the body map resolves it.
#[derive(Clone)]
pub(crate) enum BodyForm {
    One(String),
    Set { names: Vec<String> },
    Local { native: String, names: Vec<String> },
}

/// What design states for one body operand after resolution.
#[derive(Clone)]
pub(crate) enum BodyDecision {
    Unread { native: String },
    Named { native: String, bodies: Vec<BodyId> },
    Set { names: Vec<String> },
    Local { native: String, names: Vec<String> },
}

/// One body operand noted where its record is read.
#[derive(Clone)]
pub(crate) struct BodyOperand {
    pub(crate) form: BodyForm,
    pub(crate) decision: BodyDecision,
}

impl BodyOperand {
    pub(crate) fn one(native: String) -> Self {
        Self {
            decision: BodyDecision::Unread {
                native: native.clone(),
            },
            form: BodyForm::One(native),
        }
    }

    pub(crate) fn set(names: Vec<String>) -> Self {
        Self {
            decision: BodyDecision::Set {
                names: names.clone(),
            },
            form: BodyForm::Set { names },
        }
    }

    pub(crate) fn local(native: String, names: Vec<String>) -> Self {
        Self {
            decision: BodyDecision::Local {
                native: native.clone(),
                names: names.clone(),
            },
            form: BodyForm::Local { native, names },
        }
    }

    /// The arena selection copied from the current decision.
    pub(crate) fn arena(&self) -> Option<BodySelection> {
        match &self.decision {
            BodyDecision::Unread { native } => Some(BodySelection::Native(native.clone())),
            BodyDecision::Named { native, bodies } => Some(BodySelection::Resolved {
                bodies: bodies.clone().try_into().ok()?,
                native: native.clone(),
            }),
            BodyDecision::Set { names } => Some(BodySelection::NativeSet(
                NativeSelections::try_from(names.clone()).ok()?,
            )),
            BodyDecision::Local { native, names } => {
                BodySelection::local(names.clone(), native.clone()).ok()
            }
        }
    }

    /// The same operand with a candidate decision, used to test that it installs.
    pub(crate) fn with_decision(&self, decision: &BodyDecision) -> Self {
        Self {
            form: self.form.clone(),
            decision: decision.clone(),
        }
    }

    /// The native name of an unread, named, or local operand.
    pub(crate) fn native_name(&self) -> Option<&str> {
        match &self.decision {
            BodyDecision::Unread { native }
            | BodyDecision::Named { native, .. }
            | BodyDecision::Local { native, .. } => Some(native.as_str()),
            BodyDecision::Set { .. } => None,
        }
    }

    /// The named decision when every wrapper is in the body map, otherwise the current one.
    pub(crate) fn phase_named(
        &self,
        bodies: &HashMap<String, BodyId>,
        group: Option<&str>,
    ) -> BodyDecision {
        self.named_decision(bodies, group)
            .unwrap_or_else(|| self.decision.clone())
    }

    /// A local decision when every wrapper is an earlier feature's body.
    /// An operand that is already local stays as it is.
    pub(crate) fn local_upgrade(
        &self,
        earlier: &HashSet<String>,
        group: Option<&str>,
    ) -> BodyDecision {
        if matches!(self.form, BodyForm::Local { .. }) {
            return self.decision.clone();
        }
        let Some((wrappers, native)) = form_wrappers(&self.form, group) else {
            return self.decision.clone();
        };
        if !wrappers.iter().all(|wrapper| earlier.contains(wrapper)) {
            return self.decision.clone();
        }
        if BodySelection::local(wrappers.clone(), native.clone()).is_err() {
            return self.decision.clone();
        }
        BodyDecision::Local {
            native,
            names: wrappers,
        }
    }

    fn named_decision(
        &self,
        bodies: &HashMap<String, BodyId>,
        group: Option<&str>,
    ) -> Option<BodyDecision> {
        let (wrappers, native) = form_wrappers(&self.form, group)?;
        let resolved = wrappers
            .iter()
            .map(|id| bodies.get(id).cloned())
            .collect::<Option<Vec<_>>>()?;
        let members = DistinctMembers::<BodyId>::try_from(resolved).ok()?;
        Some(BodyDecision::Named {
            native,
            bodies: members.as_slice().to_vec(),
        })
    }
}

impl BodyDecision {
    pub(crate) fn still_unresolved(&self) -> bool {
        matches!(self, Self::Unread { .. } | Self::Set { .. })
    }
}

fn form_wrappers(form: &BodyForm, group: Option<&str>) -> Option<(Vec<String>, String)> {
    match form {
        BodyForm::One(native) => Some((vec![native.clone()], native.clone())),
        BodyForm::Set { names } => Some((names.clone(), group?.to_owned())),
        BodyForm::Local { native, names } => Some((names.clone(), native.clone())),
    }
}

/// Wrapper keys of one stored body, recorded when the feature is admitted.
/// The body map resolves `keys` into [`Maps::stored`].
#[derive(Clone)]
pub(crate) struct StoredJoin {
    pub(crate) feature: FeatureId,
    pub(crate) keys: Vec<String>,
}

/// One directed piece of a trimmed profile boundary.
#[derive(Clone)]
pub(crate) struct BoundaryPiece {
    pub(crate) entity: SketchEntityId,
    pub(crate) parameter_range: DirectedParameterRange,
    pub(crate) reversed: bool,
}

/// One region of a profile read. Loop members are entity ids in profile-table order.
#[derive(Clone)]
pub(crate) enum RegionRead {
    Loops {
        outer: Vec<SketchEntityId>,
        holes: Vec<Vec<SketchEntityId>>,
        /// Profile-table index of the exterior loop, copied into the arena.
        table_outer: u32,
        /// Profile-table indices of the holes, copied into the arena.
        table_holes: Vec<u32>,
    },
    Trimmed {
        outer: Vec<BoundaryPiece>,
        holes: Vec<Vec<BoundaryPiece>>,
    },
}

/// One profile noted where the selection is decided.
#[derive(Clone)]
pub(crate) enum ProfileRead {
    Native(String),
    Selection {
        sketch: SketchId,
        names: Vec<String>,
    },
    Entities {
        sketch: SketchId,
        entities: Vec<SketchEntityId>,
    },
    Regions {
        sketch: SketchId,
        regions: Vec<RegionRead>,
    },
}

impl RegionRead {
    fn arena(&self) -> Option<SketchProfileRegion> {
        match self {
            Self::Loops {
                table_outer,
                table_holes,
                ..
            } => SketchProfileRegion::loops(*table_outer, table_holes.clone()).ok(),
            Self::Trimmed { outer, holes } => SketchProfileRegion::trimmed(
                outer.iter().map(BoundaryPiece::arena).collect(),
                holes
                    .iter()
                    .map(|ring| ring.iter().map(BoundaryPiece::arena).collect())
                    .collect(),
            )
            .ok(),
        }
    }
}

impl BoundaryPiece {
    fn arena(&self) -> SketchProfileBoundaryUse {
        SketchProfileBoundaryUse {
            entity: self.entity.clone(),
            parameter_range: self.parameter_range,
            reversed: self.reversed,
        }
    }
}

impl ProfileRead {
    /// The v10 planar profile copied from this read.
    pub(crate) fn arena_planar(&self) -> Option<PlanarProfileRef> {
        match self {
            Self::Native(reference) => Some(PlanarProfileRef::native(reference.clone())),
            Self::Selection { sketch, names } => {
                PlanarProfileRef::sketch_selection(sketch.clone(), names.clone()).ok()
            }
            Self::Entities { sketch, entities } => {
                PlanarProfileRef::sketch_entities(sketch.clone(), entities.clone()).ok()
            }
            Self::Regions { sketch, regions } => {
                let regions = regions
                    .iter()
                    .map(RegionRead::arena)
                    .collect::<Option<Vec<_>>>()?;
                PlanarProfileRef::sketch_regions(sketch.clone(), regions).ok()
            }
        }
    }
}

/// Profiles and stored bodies keyed by the feature record id, except
/// [`Maps::stored`], which is keyed by the feature id both copies use.
/// Operation records live beside this map: they are not an operand list.
#[derive(Clone, Default)]
pub(crate) struct Maps {
    pub(crate) profiles: BTreeMap<String, Vec<ProfileRead>>,
    pub(crate) stored: BTreeMap<FeatureId, Vec<BodyId>>,
}

impl Maps {
    pub(crate) const EMPTY: Self = Self {
        profiles: BTreeMap::new(),
        stored: BTreeMap::new(),
    };
}

/// Resolve stored-body joins through the wrapper map. Duplicate body ids are
/// dropped, as the arena output list drops them.
pub(crate) fn resolve_stored(
    joins: impl IntoIterator<Item = StoredJoin>,
    bodies: &HashMap<String, BodyId>,
) -> BTreeMap<FeatureId, Vec<BodyId>> {
    let mut stored = BTreeMap::new();
    for join in joins {
        let ids: DistinctMembers<BodyId> = join
            .keys
            .iter()
            .filter_map(|key| bodies.get(key).cloned())
            .collect();
        stored.insert(join.feature, ids.as_slice().to_vec());
    }
    stored
}

impl ProjectionIndex<'_> {
    pub(crate) fn note_operation(&self, id: &str, operation: super::operation::Operation) {
        self.operations
            .borrow_mut()
            .insert(id.to_owned(), operation);
    }

    pub(crate) fn note_profile(&self, id: &str, read: ProfileRead) {
        self.profile_reads
            .borrow_mut()
            .entry(id.to_owned())
            .or_default()
            .push(read);
    }

    /// Notes the profile read the latest selection stored, when that selection is kept.
    pub(crate) fn keep_profile(&self, id: &str) {
        if let Some(read) = self.profiles.take_stated() {
            self.note_profile(id, read);
        }
    }
}
