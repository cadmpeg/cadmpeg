// SPDX-License-Identifier: Apache-2.0
//! A sketch and a constraint as the decoder reads them.
//!
//! The frame is the placement the sketch parser admits. A constraint holds
//! its stored properties and its one operand. `arena` makes the copies the
//! sketch arenas still carry. The design sketch and its relation are built
//! from these records.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::features::geometry::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::sketches::{
    NativeOperandField, Sketch, SketchConstraint, SketchConstraintDefinition, SketchConstraintId,
    SketchId, SketchNativeOperand, SketchPlacement, SketchProfiles,
};
use cadmpeg_ir::units::UnitVector3;

/// The placement a sketch's frame program states: origin, normal, and the
/// in-plane u axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SketchFrame {
    pub(crate) origin: Point3,
    pub(crate) normal: Vector3,
    pub(crate) u_axis: Vector3,
}

impl SketchFrame {
    /// The sketch arena's placement of this frame.
    fn arena(self) -> Option<SketchPlacement> {
        SketchPlacement::try_resolved(self.origin, self.normal, self.u_axis).ok()
    }

    /// The design frame: origin, u as x, normal as z, and z × x as y.
    pub(crate) fn design(self) -> Option<FrameValue> {
        let origin = FinitePoint3::new(self.origin)?;
        let normal = FiniteVector3::new(self.normal)?;
        let u_axis = FiniteVector3::new(self.u_axis)?;
        let x_axis = UnitVector3::normalized_nonzero(u_axis)?;
        let z_axis = UnitVector3::normalized_nonzero(normal)?;
        let y_axis = UnitVector3::normalized(z_axis.as_raw().cross(*x_axis.as_raw()))?;
        Some(FrameValue {
            origin,
            x_axis,
            y_axis,
            z_axis,
        })
    }
}

/// One sketch the decoder admits. It carries no entities: the decoder does
/// not read sketch geometry rows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchRecord {
    pub(crate) id: SketchId,
    /// The feature that owns the sketch.
    pub(crate) feature: FeatureId,
    /// The design object.
    pub(crate) native_ref: String,
    pub(crate) frame: Option<SketchFrame>,
}

impl SketchRecord {
    /// The sketch arena's copy. Its placement is unresolved until the frame
    /// parser admits one.
    pub(crate) fn arena(&self) -> Sketch {
        Sketch {
            id: self.id.clone(),
            name: None,
            configuration: None,
            visible: None,
            placement: self
                .frame
                .and_then(SketchFrame::arena)
                .unwrap_or(SketchPlacement::Unresolved {}),
            profiles: SketchProfiles::default(),
            native_ref: Some(self.native_ref.clone()),
        }
    }
}

/// The one operand a constraint range names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConstraintOperand {
    pub(crate) native_kind: NonBlankString,
    pub(crate) field: Option<NonBlankString>,
    pub(crate) role: Option<u32>,
    pub(crate) object_index: Option<u32>,
    pub(crate) native_ref: Option<String>,
}

impl ConstraintOperand {
    fn arena(&self) -> SketchNativeOperand {
        SketchNativeOperand {
            native_kind: self.native_kind.clone(),
            field: self.field.as_ref().map(|name| NativeOperandField {
                name: name.clone(),
                role: self.role,
            }),
            object_index: self.object_index,
            native_ref: self.native_ref.clone(),
        }
    }
}

/// One constraint range the decoder admits, with its stored property rows
/// and its one operand.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConstraintRecord {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SketchId,
    pub(crate) kind: NonBlankString,
    pub(crate) properties: BTreeMap<String, String>,
    pub(crate) operand: ConstraintOperand,
    pub(crate) native_ref: Option<String>,
}

impl ConstraintRecord {
    /// The sketch-constraint arena's copy.
    pub(crate) fn arena(&self) -> SketchConstraint {
        SketchConstraint {
            id: self.id.clone(),
            sketch: self.sketch.clone(),
            definition: SketchConstraintDefinition::native_with_operand(
                self.kind.clone(),
                self.properties.clone(),
                Vec::new(),
                self.operand.arena(),
            ),
            name: None,
            driving: None,
            active: None,
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: self.native_ref.clone(),
        }
    }
}
