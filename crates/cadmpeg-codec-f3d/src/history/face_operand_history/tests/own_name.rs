// SPDX-License-Identifier: Apache-2.0

use crate::test_support::history::changed_boundary_operand;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

pub(super) fn change_boundary(operand: &mut DesignFaceOperand, candidate: i64) {
    *operand = changed_boundary_operand();
    operand.candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(candidate)];
    operand.unreferenced_candidate_faces = operand.candidate_faces.clone();
}
