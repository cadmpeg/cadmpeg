// SPDX-License-Identifier: Apache-2.0
//! A sketch and a constraint as the decoder reads them.
//!
//! The frame is the placement the sketch parser admits. A constraint holds a
//! typed relation. The design sketch and its relation are built from these
//! records.

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DerivationMode, EntityRole, Planar, PlanarCurve, SketchEntity, SketchRelation,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

/// The placement a sketch's support record states: origin, normal, and the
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
        FrameValue::from_normal_and_u_axis(
            FinitePoint3::new(self.origin)?,
            FiniteVector3::new(self.normal)?,
            FiniteVector3::new(self.u_axis)?,
        )
    }
}

/// One curve read from an admitted element of a sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchCurve {
    pub(crate) id: SketchEntityId,
    /// The entity record.
    pub(crate) native_ref: String,
    pub(crate) curve: PlanarCurve,
    /// Whether no profile uses the curve. `None` where the mark is unread.
    pub(crate) construction: Option<bool>,
    /// Whether the line is a rotation axis. `None` where the mark is unread.
    pub(crate) centerline: Option<bool>,
}

/// A spline through transferred point curves of its sketch, in parameter
/// order. Its end conditions are unread, so it states no curve.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchSpline {
    pub(crate) id: SketchEntityId,
    /// The entity record.
    pub(crate) native_ref: String,
    pub(crate) fits: Vec<SketchEntityId>,
}

/// An element that a sketch computes from model geometry.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchProjection {
    pub(crate) id: SketchEntityId,
    /// The entity record.
    pub(crate) native_ref: String,
    /// The stored result. `None` where it has no reading.
    pub(crate) curve: Option<PlanarCurve>,
    /// Whether no profile uses the curve. `None` where the mark is unread.
    pub(crate) construction: Option<bool>,
    /// Whether the line is a rotation axis. `None` where the mark is unread.
    pub(crate) centerline: Option<bool>,
    pub(crate) mode: DerivationMode,
    /// The entity that selects the model geometry.
    pub(crate) source: Option<u32>,
    /// The place among the elements of the source, where it has several.
    pub(crate) piece: Option<u32>,
}

/// What a sketch stores of its elements that is not read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Unread {
    #[default]
    Nothing,
    /// The source or the offset of an element. Each curve is read.
    Source,
    /// An element that can have a curve.
    Curve,
}

/// One sketch the decoder admits.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchRecord {
    pub(crate) id: SketchId,
    /// The feature that owns the sketch.
    pub(crate) feature: FeatureId,
    /// The design object, or the paired object record of a compact sketch.
    pub(crate) native_ref: String,
    /// Established by a compact entity definition. Only a
    /// compact sketch reads curves from its roster.
    pub(crate) compact: bool,
    pub(crate) frame: Option<SketchFrame>,
    /// Curves read from the roster. Empty when none were read.
    pub(crate) curves: Vec<SketchCurve>,
    /// Splines read from the roster. Each fit point is one of `curves`.
    pub(crate) splines: Vec<SketchSpline>,
    /// Elements that the sketch computes from model geometry.
    pub(crate) projections: Vec<SketchProjection>,
    /// The ends of the lines whose length a constraint states.
    pub(crate) line_ends: Vec<SketchEntity<Planar>>,
    /// The points that stand at the ends and the centers of curves, each with
    /// one such role.
    pub(crate) roles: Vec<(SketchEntityId, EntityRole<Planar>)>,
    /// A `ConstraintDYS` record of the sketch did not transfer as a typed constraint.
    pub(crate) unstated_constraints: bool,
    pub(crate) unread: Unread,
}

impl SketchRecord {
    /// Each element that has a curve, with its record.
    pub(crate) fn drawn(&self) -> impl Iterator<Item = (&SketchEntityId, &str, &PlanarCurve)> {
        let curves = self
            .curves
            .iter()
            .map(|curve| (&curve.id, curve.native_ref.as_str(), &curve.curve));
        curves.chain(self.projections.iter().filter_map(|element| {
            Some((
                &element.id,
                element.native_ref.as_str(),
                element.curve.as_ref()?,
            ))
        }))
    }
}

/// One constraint the decoder admits.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConstraintRecord {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SketchId,
    pub(crate) relation: SketchRelation<Planar>,
    pub(crate) native_ref: Option<String>,
}
