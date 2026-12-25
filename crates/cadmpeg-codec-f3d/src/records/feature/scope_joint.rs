// SPDX-License-Identifier: Apache-2.0
//! The joints that the assembly scopes of a Design store, as its joint
//! features read them. No arena holds them.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ops::shared::JointMotion;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::JointId;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;

use super::assembly::{DesignAssemblyLimitKind, DesignJointFrameSense};

const CONSTRUCTION_RECORD_PREFIX: &str = "construction-record#";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScopeJoint {
    pub(crate) id: JointId,
    pub(crate) scope: String,
    pub(crate) form: JointForm,
    pub(crate) connectors: [Connector; 2],
    pub(crate) sense: Option<DesignJointFrameSense>,
    pub(crate) refused: bool,
}

impl ScopeJoint {
    pub(crate) fn has_native_connector(&self) -> bool {
        self.connectors
            .iter()
            .any(|connector| connector.operand.is_native_connector())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JointForm {
    Motion(ScopeMotion),
    /// A coupling of two revolute joints: the turn of the second per turn of
    /// the first.
    Gears {
        ratio: FiniteReal,
        joints: [JointId; 2],
    },
    /// A coupling of a revolute joint and a slider, in this order: the turn of
    /// the first in radians per millimetre of travel of the second.
    RackPinion {
        ratio: FiniteReal,
        joints: [JointId; 2],
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScopeMotion {
    pub(crate) kind: JointMotion,
    /// In radians.
    pub(crate) angle: FiniteReal,
    pub(crate) offset: [FiniteReal; 3],
    pub(crate) limits: Option<ScopeLimits>,
}

impl ScopeMotion {
    pub(crate) const RIGID: Self = Self {
        kind: JointMotion::Rigid,
        angle: FiniteReal::ZERO,
        offset: [FiniteReal::ZERO; 3],
        limits: None,
    };

    pub(crate) fn is_displaced(&self) -> bool {
        self.angle.get() != 0.0 || self.offset.iter().any(|value| value.get() != 0.0)
    }
}

/// The limits a scope's limit owners store, in order: radians, or
/// millimetres for a linear limit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScopeLimits {
    pub(crate) kind: DesignAssemblyLimitKind,
    pub(crate) minimum: FiniteReal,
    pub(crate) maximum: FiniteReal,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Connector {
    pub(crate) operand: Operand,
    pub(crate) frame: Transform,
    pub(crate) member_root: Option<ProductDefinitionId>,
    pub(crate) origin: Option<OperandContainer>,
}

const ORIGIN_OBJECT: &str = "00000000-0000-0000-0000-000000000000";

impl Connector {
    pub(crate) fn names_origin(&self) -> bool {
        self.operand.object == ORIGIN_OBJECT
            && self.operand.subelements.is_empty()
            && match self.operand.container {
                OperandContainer::Root => true,
                OperandContainer::Occurrence { .. } => self.member_root.is_some(),
                OperandContainer::External { .. } => false,
            }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Operand {
    pub(crate) container: OperandContainer,
    pub(crate) object: String,
    pub(crate) subelements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OperandContainer {
    /// The definition that owns the joint.
    Root,
    /// An occurrence, and the final identity segments of the occurrences
    /// nested below it, outermost first.
    Occurrence {
        occurrence: OccurrenceId,
        occurrence_path: Vec<String>,
    },
    /// An external document, by the identity the file stores of it.
    External { document: Option<NonBlankString> },
}

impl Operand {
    pub(crate) fn root(object: String, subelements: Vec<String>) -> Self {
        Self {
            container: OperandContainer::Root,
            object,
            subelements,
        }
    }

    pub(crate) fn occurrence(
        occurrence: OccurrenceId,
        object: String,
        subelements: Vec<String>,
    ) -> Self {
        Self {
            container: OperandContainer::Occurrence {
                occurrence,
                occurrence_path: Vec::new(),
            },
            object,
            subelements,
        }
    }

    pub(crate) fn native_connector(scope: String, construction_record_index: u32) -> Self {
        Self::external(
            None,
            scope,
            vec![format!(
                "{CONSTRUCTION_RECORD_PREFIX}{construction_record_index}"
            )],
        )
    }

    pub(crate) fn is_native_connector(&self) -> bool {
        matches!(
            self.container,
            OperandContainer::External { document: None }
        ) && matches!(
            self.subelements.as_slice(),
            [record] if record.starts_with(CONSTRUCTION_RECORD_PREFIX)
        )
    }

    pub(crate) fn external(
        document: Option<NonBlankString>,
        object: String,
        subelements: Vec<String>,
    ) -> Self {
        Self {
            container: OperandContainer::External { document },
            object,
            subelements,
        }
    }
}

#[cfg(test)]
impl ScopeJoint {
    pub(crate) fn fixed(id: &str, scope: &str, operands: [Operand; 2]) -> Self {
        Self {
            id: JointId::mint(id).unwrap(),
            scope: scope.to_owned(),
            form: JointForm::Motion(ScopeMotion::RIGID),
            connectors: operands.map(|operand| Connector {
                operand,
                frame: Transform::identity(),
                member_root: None,
                origin: None,
            }),
            sense: None,
            refused: false,
        }
    }

    #[track_caller]
    pub(crate) fn motion(&self) -> &ScopeMotion {
        let JointForm::Motion(motion) = &self.form else {
            panic!("a motion: {:?}", self.form)
        };
        motion
    }
}

pub(crate) fn first_by_scope(joints: &[ScopeJoint]) -> BTreeMap<&str, &ScopeJoint> {
    let mut first = BTreeMap::new();
    for joint in joints {
        first.entry(joint.scope.as_str()).or_insert(joint);
    }
    first
}

rewrite_native_record!(ScopeJoint, []; {id, scope, form, connectors, sense, refused});
rewrite_native_enum!(JointForm, []; {
    Motion(motion),
    Gears {ratio, joints},
    RackPinion {ratio, joints},
});
rewrite_native_scalar!(ScopeMotion);
rewrite_native_record!(Connector, []; {operand, frame, member_root, origin});
rewrite_native_record!(Operand, []; {container, object, subelements});
rewrite_native_enum!(OperandContainer, []; {
    Root,
    Occurrence {occurrence, occurrence_path},
    External {document},
});
