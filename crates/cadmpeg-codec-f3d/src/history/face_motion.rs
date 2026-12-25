// SPDX-License-Identifier: Apache-2.0
//! Face motion classification and historical transition face binding.

use cadmpeg_ir::transform::Transform;

pub(crate) mod binding;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FaceMotion {
    Translate {
        direction: cadmpeg_ir::units::DirectionAboveEpsilon,
        distance: cadmpeg_ir::scalar::Length,
    },
    Rotate {
        axis_origin: cadmpeg_ir::units::FinitePoint3,
        axis_dir: cadmpeg_ir::units::DirectionAboveEpsilon,
        angle: cadmpeg_ir::scalar::Angle,
    },
    Transform {
        transform: Transform,
    },
    Offset {
        distance: cadmpeg_ir::scalar::Length,
    },
}
