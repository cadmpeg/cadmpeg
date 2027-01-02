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
pub struct ScopeJoint {
    pub id: JointId,
    pub scope: String,
    pub form: JointForm,
    pub connectors: [Connector; 2],
    pub sense: Option<DesignJointFrameSense>,
    pub refused: bool,
}

impl ScopeJoint {
    pub fn has_native_connector(&self) -> bool {
        self.connectors
            .iter()
            .any(|connector| connector.operand.is_native_connector())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum JointForm {
    Motion(ScopeMotion),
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
pub struct ScopeMotion {
    pub kind: JointMotion,
    pub angle: FiniteReal,
    pub offset: [FiniteReal; 3],
    pub limits: Option<ScopeLimits>,
}

impl ScopeMotion {
    pub const RIGID: Self = Self {
        kind: JointMotion::Rigid,
        angle: FiniteReal::ZERO,
        offset: [FiniteReal::ZERO; 3],
        limits: None,
    };
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopeLimits {
    pub kind: DesignAssemblyLimitKind,
    pub minimum: FiniteReal,
    pub maximum: FiniteReal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Connector {
    pub operand: Operand,
    pub frame: Transform,
    pub member_root: Option<ProductDefinitionId>,
    pub origin: Option<OperandContainer>,
    /// The feature of the `JointOrigin` scope that the reference of a connector
    /// with a root path names.
    pub joint_origin: Option<String>,
}

const ORIGIN_OBJECT: &str = "00000000-0000-0000-0000-000000000000";

impl Connector {
    pub fn names_origin(&self) -> bool {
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
pub struct Operand {
    pub container: OperandContainer,
    pub object: String,
    pub subelements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperandContainer {
    Root,
    Occurrence {
        occurrence: OccurrenceId,
        occurrence_path: Vec<String>,
    },
    External {
        document: Option<NonBlankString>,
    },
}

impl Operand {
    pub fn root(object: String, subelements: Vec<String>) -> Self {
        Self {
            container: OperandContainer::Root,
            object,
            subelements,
        }
    }

    pub fn occurrence(occurrence: OccurrenceId, object: String, subelements: Vec<String>) -> Self {
        Self {
            container: OperandContainer::Occurrence {
                occurrence,
                occurrence_path: Vec::new(),
            },
            object,
            subelements,
        }
    }

    pub fn native_connector(scope: String, construction_record_index: u32) -> Self {
        Self::external(
            None,
            scope,
            vec![format!(
                "{CONSTRUCTION_RECORD_PREFIX}{construction_record_index}"
            )],
        )
    }

    pub fn is_native_connector(&self) -> bool {
        matches!(
            self.container,
            OperandContainer::External { document: None }
        ) && matches!(
            self.subelements.as_slice(),
            [record] if record.starts_with(CONSTRUCTION_RECORD_PREFIX)
        )
    }

    pub fn external(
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

impl ScopeJoint {
    pub fn try_fixed(
        id: &str,
        scope: &str,
        operands: [Operand; 2],
    ) -> Result<Self, cadmpeg_ir::ids::IdentityError> {
        Ok(Self {
            id: JointId::mint(id)?,
            scope: scope.to_owned(),
            form: JointForm::Motion(ScopeMotion::RIGID),
            connectors: operands.map(|operand| Connector {
                operand,
                frame: Transform::identity(),
                member_root: None,
                origin: None,
                joint_origin: None,
            }),
            sense: None,
            refused: false,
        })
    }

    pub fn motion(&self) -> Option<&ScopeMotion> {
        match &self.form {
            JointForm::Motion(motion) => Some(motion),
            _ => None,
        }
    }
}

pub fn first_by_scope(joints: &[ScopeJoint]) -> BTreeMap<&str, &ScopeJoint> {
    let mut first = BTreeMap::new();
    for joint in joints {
        first.entry(joint.scope.as_str()).or_insert(joint);
    }
    first
}

cadmpeg_ir::impl_rewrite_fields!(
    ScopeJoint,
    ["record fields", "record fields"];
    id, scope, form, connectors, sense, refused
);
cadmpeg_ir::rewrite_enum_identity!(JointForm, []; {
    Motion(motion),
    Gears {ratio, joints},
    RackPinion {ratio, joints},
});
cadmpeg_ir::rewrite_scalar!(ScopeMotion);
cadmpeg_ir::rewrite_scalar!(DesignJointFrameSense);
cadmpeg_ir::impl_rewrite_fields!(
    Connector,
    ["record fields", "record fields"];
    operand, frame, member_root, origin, joint_origin
);
cadmpeg_ir::impl_rewrite_fields!(
    Operand,
    ["record fields", "record fields"];
    container, object, subelements
);
cadmpeg_ir::rewrite_enum_identity!(OperandContainer, []; {
    Root,
    Occurrence {occurrence, occurrence_path},
    External {document},
});
