// SPDX-License-Identifier: Apache-2.0
//! The name that the relation record of an assembly item stores.

use serde::{Deserialize, Serialize};

use super::scope::DesignFeatureKind;
use crate::records::identity::Located;

/// The kind of an assembly relation, which gives the word of its default name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignRelationKind {
    Rigid,
    Revolute,
    Slider,
    Cylindrical,
    PinSlot,
    Planar,
    Ball,
    RigidGroup,
    MotionLink,
    ConstraintSet,
}

impl DesignRelationKind {
    /// The kind of a joint record with the kind code `code`.
    pub(crate) fn of_joint_code(code: u32) -> Option<Self> {
        Some(match code {
            0 => Self::Rigid,
            1 => Self::Revolute,
            2 => Self::Slider,
            4 => Self::Cylindrical,
            6 => Self::PinSlot,
            7 => Self::Planar,
            8 => Self::Ball,
            11 => Self::RigidGroup,
            _ => return None,
        })
    }

    /// The word of the default name in an English application session.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Rigid => "Rigid",
            Self::Revolute => "Revolute",
            Self::Slider => "Slider",
            Self::Cylindrical => "Cylindrical",
            Self::PinSlot => "Pin-Slot",
            Self::Planar => "Planar",
            Self::Ball => "Ball",
            Self::RigidGroup => "Rigid Group",
            Self::MotionLink => "Motion Link",
            Self::ConstraintSet => "Constraint Set",
        }
    }
}

/// The name of an assembly item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignItemName {
    /// The name that the record stores.
    Stored(Located<String>),
    /// The kind and the ordinal of a record that stores no name. The relations
    /// of one component share one count.
    Numbered {
        relation: DesignRelationKind,
        ordinal: Located<u32>,
    },
}

impl DesignItemName {
    /// Whether a scope of the family `kind` can have this name.
    pub(crate) fn fits(&self, kind: &DesignFeatureKind) -> bool {
        match self {
            Self::Stored(name) => {
                !name.value.trim().is_empty()
                    && !name.value.chars().any(char::is_control)
                    && matches!(
                        kind,
                        DesignFeatureKind::Assemble
                            | DesignFeatureKind::AsBuilt
                            | DesignFeatureKind::GeometricRelationship
                    )
            }
            Self::Numbered { relation, ordinal } => {
                !matches!(ordinal.value, 0 | u32::MAX)
                    && match relation {
                        DesignRelationKind::MotionLink => *kind == DesignFeatureKind::MotionLink,
                        DesignRelationKind::ConstraintSet => {
                            *kind == DesignFeatureKind::GeometricRelationship
                        }
                        _ => matches!(
                            kind,
                            DesignFeatureKind::Assemble | DesignFeatureKind::AsBuilt
                        ),
                    }
            }
        }
    }
}
