// SPDX-License-Identifier: Apache-2.0
//! The nodes of a part's history, with what the sketch passes read of them
//! and the sketches that they bind to them.

use crate::classification::PrincipalPlane;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::{FinitePoint3, OrthogonalPlaneFrame};
use cadmpeg_ir::transform::Transform;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub(crate) id: FeatureId,
    pub(crate) name: Option<String>,
    pub(crate) suppressed: bool,
    pub(crate) native_ref: String,
    pub(crate) role: Role,
    pub(crate) references: Vec<FeatureId>,
    pub(crate) repeats: Option<FeatureId>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Role {
    Sketch(Option<SketchId>),
    Dissected(FeatureId),
    SpatialSketch(Option<SpatialSketchId>),
    Block(Option<SketchId>),
    Instance {
        block: Option<(u32, FeatureId)>,
        host: Option<FeatureId>,
        origin: Option<FinitePoint3>,
        placement: Option<Transform>,
    },
    Plane(Plane),
    Extrude(Profile),
    Revolve(Profile),
    Sweep {
        profile: Profile,
        path: bool,
    },
    LinearPattern,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Plane {
    Principal(PrincipalPlane),
    Placed {
        frame: OrthogonalPlaneFrame,
        constructed: bool,
    },
    Offset {
        reference: Option<PlaneReference>,
        distance: Length,
        stored: Option<(Vector3, Vector3)>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlaneReference {
    Feature(FeatureId),
    Support(OrthogonalPlaneFrame),
    Face,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Profile {
    Unread,
    Record(String),
    Sketch(SketchId),
}

impl Node {
    pub(crate) fn sketch(&self) -> Option<&SketchId> {
        match &self.role {
            Role::Sketch(sketch) => sketch.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn owned_sketch(&self) -> Option<(&SketchId, bool)> {
        match &self.role {
            Role::Sketch(sketch) => Some((sketch.as_ref()?, false)),
            Role::Block(sketch) => Some((sketch.as_ref()?, true)),
            _ => None,
        }
    }

    pub(crate) fn spatial_sketch(&self) -> Option<&SpatialSketchId> {
        match &self.role {
            Role::SpatialSketch(sketch) => sketch.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn is_unbound_sketch(&self) -> bool {
        self.role == Role::Sketch(None)
    }
}
