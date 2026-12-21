// SPDX-License-Identifier: Apache-2.0
//! A sketch and a constraint as the decoder reads them.
//!
//! The frame is the placement the sketch parser admits. A constraint holds
//! its stored properties and its one operand. The design sketch and its
//! relation are built from these records.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

/// The placement a sketch's frame program states: origin, normal, and the
/// in-plane u axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SketchFrame {
    pub(crate) origin: Point3,
    pub(crate) normal: Vector3,
    pub(crate) u_axis: Vector3,
}

impl SketchFrame {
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

/// One curve read from an admitted point, line, or circle packet.
/// Construction is unread.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchCurve {
    pub(crate) id: SketchEntityId,
    /// The entity record.
    pub(crate) native_ref: String,
    pub(crate) curve: PlanarCurve,
}

/// One sketch the decoder admits.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchRecord {
    pub(crate) id: SketchId,
    /// The feature that owns the sketch.
    pub(crate) feature: FeatureId,
    /// The design object, or the paired object record of a compact sketch.
    pub(crate) native_ref: String,
    /// Established by a compact `PRTSketch`/`Sketch` entity definition. Only a
    /// compact sketch reads curves from its roster.
    pub(crate) compact: bool,
    pub(crate) frame: Option<SketchFrame>,
    /// Point, line, and circle curves read from the roster. Empty when none
    /// were read.
    pub(crate) curves: Vec<SketchCurve>,
    /// A `ConstraintDYS` record of the sketch did not transfer as a typed constraint.
    pub(crate) unstated_constraints: bool,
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

/// A typed compact constraint, with transferred sketch-entity operands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TypedConstraint {
    Horizontal(SketchEntityId),
    Vertical(SketchEntityId),
    Parallel(SketchEntityId, SketchEntityId),
}

impl TypedConstraint {
    pub(crate) fn kind(&self) -> NonBlankString {
        match self {
            Self::Horizontal(_) => cadmpeg_core::nonblank_literal!("Horizontal"),
            Self::Vertical(_) => cadmpeg_core::nonblank_literal!("Vertical"),
            Self::Parallel(_, _) => cadmpeg_core::nonblank_literal!("Parallel"),
        }
    }
}

/// One constraint the decoder admits, with its stored property rows
/// and its operands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConstraintRecord {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SketchId,
    pub(crate) kind: NonBlankString,
    pub(crate) properties: BTreeMap<String, String>,
    pub(crate) operand: ConstraintOperand,
    pub(crate) typed: Option<TypedConstraint>,
    pub(crate) native_ref: Option<String>,
}
