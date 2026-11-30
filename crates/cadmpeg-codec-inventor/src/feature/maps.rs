// SPDX-License-Identifier: Apache-2.0
//! Codec reads of body operands, profiles, and stored bodies.
//!
//! Design states these. The v10 selections and profiles filled afterwards are
//! copies of the same reads.

use std::collections::{BTreeMap, HashMap};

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
        entities: Vec<SketchEntityId>,
    },
    Regions {
        sketch: SketchId,
        regions: Vec<RegionRead>,
    },
}

/// The four facts design states for this unit, keyed by the feature record id
/// except [`Maps::stored`], which is keyed by the feature id both copies use.
#[derive(Clone, Default)]
pub(crate) struct Maps {
    pub(crate) selections: BTreeMap<String, Vec<BodyOperand>>,
    pub(crate) profiles: BTreeMap<String, Vec<ProfileRead>>,
    pub(crate) stored: BTreeMap<FeatureId, Vec<BodyId>>,
}

impl Maps {
    pub(crate) const EMPTY: Self = Self {
        selections: BTreeMap::new(),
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
    pub(crate) fn note_bodies(&self, id: &str, operands: Vec<BodyOperand>) {
        self.body_reads.borrow_mut().insert(id.to_owned(), operands);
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
