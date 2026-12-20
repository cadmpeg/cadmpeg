// SPDX-License-Identifier: Apache-2.0
//! Codec reads of body operands, profiles, and stored bodies.
//!
//! Design states these.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::regions::TrimmedUse;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::BodyId;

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

    /// A body operand whose members one record groups under its own identity.
    pub(crate) fn grouped(native: String, names: Vec<String>) -> Self {
        Self {
            decision: BodyDecision::Set {
                names: names.clone(),
            },
            form: BodyForm::Local { native, names },
        }
    }

    /// The record's own names of the operand's members, with the grouping
    /// record.
    pub(crate) fn grouped_names(&self) -> Option<(&str, &[String])> {
        match &self.form {
            BodyForm::Local { native, names } => Some((native.as_str(), names.as_slice())),
            _ => None,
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

    /// Whether both operands name one body.
    pub(super) fn shares_body(&self, other: &Self) -> bool {
        match (&self.decision, &other.decision) {
            (BodyDecision::Named { bodies, .. }, BodyDecision::Named { bodies: others, .. }) => {
                bodies.iter().any(|body| others.contains(body))
            }
            _ => false,
        }
    }

    /// Names the bodies when every wrapper is in the body map. An operand that
    /// stays unread becomes local to `earlier` features that produce it.
    pub(super) fn resolve(
        &mut self,
        bodies: &HashMap<String, BodyId>,
        earlier: Option<&HashSet<String>>,
        group: Option<&str>,
    ) {
        if let Some(named) = self.named_decision(bodies, group) {
            self.decision = named;
        } else if let Some(earlier) = earlier.filter(|_| self.decision.still_unresolved()) {
            self.decision = self.local_upgrade(earlier, group);
        }
    }

    /// A local decision when every wrapper is an earlier feature's body.
    /// An operand that is already local stays as it is.
    fn local_upgrade(&self, earlier: &HashSet<String>, group: Option<&str>) -> BodyDecision {
        if matches!(self.form, BodyForm::Local { .. }) {
            return self.decision.clone();
        }
        let Some((wrappers, native)) = form_wrappers(&self.form, group) else {
            return self.decision.clone();
        };
        if !wrappers.iter().all(|wrapper| earlier.contains(wrapper)) {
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
        let distinct = resolved.iter().collect::<HashSet<_>>().len() == resolved.len();
        distinct.then_some(BodyDecision::Named {
            native,
            bodies: resolved,
        })
    }
}

impl BodyDecision {
    fn still_unresolved(&self) -> bool {
        matches!(self, Self::Unread { .. } | Self::Set { .. })
    }
}

/// The wrappers of an operand, and the record that names them as one. An empty
/// set names nothing: the record is not a pick of its own.
fn form_wrappers(form: &BodyForm, group: Option<&str>) -> Option<(Vec<String>, String)> {
    match form {
        BodyForm::One(native) => Some((vec![native.clone()], native.clone())),
        BodyForm::Set { names } if names.is_empty() => None,
        BodyForm::Set { names } => Some((names.clone(), group?.to_owned())),
        BodyForm::Local { native, names } => Some((names.clone(), native.clone())),
    }
}

/// One directed piece of a trimmed profile boundary.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BoundaryPiece {
    pub(crate) entity: SketchEntityId,
    pub(crate) parameter_range: DirectedParameterRange,
    pub(crate) reversed: bool,
}

impl<'a> From<&'a BoundaryPiece> for TrimmedUse<'a> {
    fn from(piece: &'a BoundaryPiece) -> Self {
        Self {
            entity: &piece.entity,
            interval: piece.parameter_range.endpoints(),
            reversed: piece.reversed,
        }
    }
}

/// One region of a profile read. Loop members are entity ids in profile-table order.
#[derive(Debug, Clone, PartialEq)]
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
#[derive(Debug, Clone, PartialEq)]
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

impl ProjectionIndex<'_> {
    pub(crate) fn note_operation(&self, id: &str, operation: super::operation::Operation) {
        self.operations
            .borrow_mut()
            .insert(id.to_owned(), operation);
    }
}
