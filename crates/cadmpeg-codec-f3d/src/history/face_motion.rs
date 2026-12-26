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

pub(crate) fn offset_face_selection(
    distance: cadmpeg_ir::scalar::Length,
    history: &cadmpeg_f3d_native::history_records::AsmHistory,
    states: (
        &cadmpeg_f3d_native::history_records::AsmDeltaState,
        &cadmpeg_f3d_native::history_records::AsmDeltaState,
    ),
    topologies: (
        &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
        &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    ),
    members: &[u32],
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
) -> Option<Vec<i64>> {
    binding::selected_in_topologies(
        members,
        &FaceMotion::Offset { distance },
        history,
        states,
        topologies,
        &[operand],
    )
}
