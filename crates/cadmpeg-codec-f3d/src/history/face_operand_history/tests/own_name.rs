// SPDX-License-Identifier: Apache-2.0

use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::changed_boundary_operand;

pub(super) fn change_boundary(operand: &mut DesignFaceOperand, candidate: i64) {
    *operand = changed_boundary_operand();
    operand.candidate_faces = vec![crate::ids::brep_face_id(candidate)];
    operand.unreferenced_candidate_faces = operand.candidate_faces.clone();
}
