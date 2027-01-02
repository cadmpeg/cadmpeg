// SPDX-License-Identifier: Apache-2.0
//! Whether the document settles what an instance shows (§5.11, Unstated
//! values).

use std::fmt;

use crate::design::ids::{ArrangementId, ConfigurationId};
use crate::ids::ProductDefinitionId;
use crate::queries::EditError;

/// A record through which a value resolves and which leaves the value open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unsettled<'ir> {
    /// The scope of the definition is marked.
    Scope(&'ir ProductDefinitionId),
    /// The configuration is marked.
    Configuration(&'ir ConfigurationId),
    /// The arrangement is marked.
    Arrangement(&'ir ArrangementId),
    /// The document does not hold the configuration.
    UnknownConfiguration(&'ir ConfigurationId),
    /// The configuration is its own ancestor.
    ConfigurationCycle(&'ir ConfigurationId),
}

impl<'ir> Unsettled<'ir> {
    /// The id of the record. A scope has that of its definition.
    #[must_use]
    pub fn record(self) -> &'ir str {
        match self {
            Self::Scope(definition) => definition.as_str(),
            Self::Arrangement(arrangement) => arrangement.as_str(),
            Self::Configuration(configuration)
            | Self::UnknownConfiguration(configuration)
            | Self::ConfigurationCycle(configuration) => configuration.as_str(),
        }
    }
}

impl Unsettled<'_> {
    /// Whether the record is marked, and not missing or its own ancestor.
    pub(super) const fn is_mark(self) -> bool {
        match self {
            Self::Scope(_) | Self::Configuration(_) | Self::Arrangement(_) => true,
            Self::UnknownConfiguration(_) | Self::ConfigurationCycle(_) => false,
        }
    }
}

impl From<Unsettled<'_>> for EditError {
    fn from(reason: Unsettled<'_>) -> Self {
        match reason {
            Unsettled::UnknownConfiguration(id) => Self::UnknownConfiguration(id.clone()),
            Unsettled::ConfigurationCycle(id) => Self::ConfigurationCycle(id.clone()),
            Unsettled::Scope(_) | Unsettled::Configuration(_) | Unsettled::Arrangement(_) => {
                Self::Unstated(reason.record().to_owned())
            }
        }
    }
}

impl fmt::Display for Unsettled<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        EditError::from(*self).fmt(f)
    }
}

/// The values of an instance in the current state, and whether the document
/// settles them.
///
/// It speaks for the instance as a whole and not for each value. The current
/// pose of an occurrence settles its placement (§5.11, Current values), and
/// the instance is open nevertheless where its suppression, its prototype or
/// its representation resolves through a marked record: what it shows is not
/// known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Standing<'ir, T> {
    /// The value of the current state.
    Settled(T),
    /// The value of the current state is not known.
    Open {
        /// The value that the records state, level by level (§5.11,
        /// Resolution): a marked record gives what it states, as one that is
        /// stated in full does, and the next level what it leaves out.
        ///
        /// A configuration that the document does not hold, or whose
        /// ancestors do not end, is no level. Neither it nor its scope then
        /// puts an arrangement in force. A
        /// [colour](crate::queries::DisplayQueries::color) has no held value
        /// there.
        held: T,
        /// The record that leaves it open.
        reason: Unsettled<'ir>,
    },
}

impl<'ir, T> Standing<'ir, T> {
    pub(crate) fn new(held: T, reason: Option<Unsettled<'ir>>) -> Self {
        match reason {
            None => Self::Settled(held),
            Some(reason) => Self::Open { held, reason },
        }
    }

    /// The value, settled or [held](Self::Open). A caller says with this call
    /// that it takes a value which the document can leave open.
    #[must_use]
    pub fn or_as_held(self) -> T {
        match self {
            Self::Settled(held) | Self::Open { held, .. } => held,
        }
    }

    /// The record that leaves the value open.
    #[must_use]
    pub const fn reason(&self) -> Option<Unsettled<'ir>> {
        match self {
            Self::Settled(_) => None,
            Self::Open { reason, .. } => Some(*reason),
        }
    }

    /// The same standing of a reference to the value.
    #[must_use]
    pub const fn as_ref(&self) -> Standing<'ir, &T> {
        match self {
            Self::Settled(held) => Standing::Settled(held),
            Self::Open { held, reason } => Standing::Open {
                held,
                reason: *reason,
            },
        }
    }
}
