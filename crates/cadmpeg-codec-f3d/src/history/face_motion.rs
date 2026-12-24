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
    history: &crate::history_records::AsmHistory,
    states: (
        &crate::history_records::AsmDeltaState,
        &crate::history_records::AsmDeltaState,
    ),
    topologies: (
        &crate::history_records::AsmHistoricalTopology,
        &crate::history_records::AsmHistoricalTopology,
    ),
    members: &[u32],
    operand: &crate::records::topology::face::DesignFaceOperand,
) -> Option<Vec<i64>> {
    binding::selected_in_topologies(
        members,
        &FaceMotion::Offset { distance },
        std::slice::from_ref(history),
        history,
        states,
        topologies,
        &[operand],
    )
}
